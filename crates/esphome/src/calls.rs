//! Ce qu'un appareil ESPHome demande à une maison Home Assistant.
//!
//! Un écran nomme ce qu'il pilote, comme `light.salon`. Un administrateur choisit
//! l'appareil qui répond à ce nom. Genkano comprend ensuite les actions
//! courantes et donne les valeurs demandées, écrites comme Home Assistant.

use std::collections::BTreeMap;

use genkano_model::{
    Capability, Celsius, Color, Command, DeviceStates, HeatingMode, Hue, Mired, Percent, State, Vacuum,
};

use crate::wire::{Value, fields};

const NAME_MAX: usize = 100;

/// Un nom d'entité, comme `light.salon`.
pub(crate) fn is_name(name: &str) -> bool {
    let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let parts = name.split_once('.');
    name.len() <= NAME_MAX
        && parts.is_some_and(|(domain, name)| {
            !domain.is_empty() && !name.is_empty() && (domain.to_owned() + name).chars().all(known)
        })
}

/// Une action demandée par l'appareil.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Action {
    /// Par exemple `light.turn_on`.
    name: String,
    data: BTreeMap<String, String>,
    /// Le numéro à rendre avec la réponse, ou zéro.
    pub id: u32,
    /// Un message pour les automatisations de Home Assistant, sans effet ici.
    pub is_event: bool,
}

impl Action {
    /// Lit une demande. `Err` si un calcul de Home Assistant y est écrit.
    pub fn read(payload: &[u8]) -> Option<Result<Self, String>> {
        let all = fields(payload)?;
        let pairs = |wanted: u32| {
            let maps = all.iter().filter(move |(field, _)| *field == wanted);
            maps.filter_map(|(_, value)| {
                let pair = fields(value.bytes())?;
                let text = |wanted| pair.iter().find(|(field, _)| *field == wanted).map(|(_, value)| value.text());
                Some((text(1)?, text(2).unwrap_or_default()))
            })
        };
        let find =
            |wanted| all.iter().find(|(field, _)| *field == wanted).map_or(Value::Number(0), |(_, value)| *value);
        let variables: BTreeMap<_, _> = pairs(4).collect();
        let mut data: BTreeMap<_, _> = pairs(2).collect();
        for (name, template) in pairs(3) {
            match filled(&template, &variables) {
                Some(value) => data.insert(name, value),
                None => return Some(Err(template)),
            };
        }
        Some(Ok(Self {
            name: find(1).text(),
            data,
            id: u32::try_from(find(6).number()).unwrap_or_default(),
            is_event: find(5).is_true(),
        }))
    }

    /// Le nom de l'action, pour le journal.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Les noms des appareils visés.
    pub fn targets(&self) -> Vec<String> {
        let written = self.data.get("entity_id").map_or("", String::as_str);
        written.split(',').map(bare).filter(|name| is_name(name)).map(str::to_owned).collect()
    }

    /// Ce qu'il faut demander à un appareil dans cet état. Rien pour une action
    /// que Genkano ne connaît pas.
    pub fn commands(&self, states: &DeviceStates) -> Option<Vec<Command>> {
        let (domain, verb) = self.name.split_once('.')?;
        let on = matches!(states.get(Capability::Power), Some(State::Power(true)));
        let open =
            matches!(states.get(Capability::CoverPosition), Some(State::CoverPosition(open)) if open > Percent::MIN);
        Some(match (domain, verb) {
            // Ouvrir une porte depuis un écran sans compte serait trop facile.
            ("lock" | "scene" | "script" | "automation", _) => return None,
            ("cover", "open_cover") => vec![Command::SetCoverPosition(Percent::MAX)],
            ("cover", "close_cover") => vec![Command::SetCoverPosition(Percent::MIN)],
            ("cover", "toggle") => vec![Command::SetCoverPosition(if open { Percent::MIN } else { Percent::MAX })],
            ("cover", "set_cover_position") => vec![Command::SetCoverPosition(percent(self.number("position")?)?)],
            ("climate", "set_temperature") => {
                let target = Celsius::try_from((self.number("temperature")? * 10.0).round() as i64).ok()?;
                vec![Command::SetTargetTemperature(target)]
            }
            ("climate", "set_hvac_mode") => vec![Command::SetHeatingMode(match self.data.get("hvac_mode")?.as_str() {
                "off" => HeatingMode::Off,
                "heat" => HeatingMode::Heat,
                "auto" | "heat_cool" => HeatingMode::Auto,
                _ => return None,
            })],
            (_, "turn_off") => vec![Command::SetPower(false)],
            (_, "toggle") if on => vec![Command::SetPower(false)],
            (_, "turn_on" | "toggle") => self.light(states, on),
            _ => return None,
        })
    }

    /// Allume, avec les réglages demandés.
    fn light(&self, states: &DeviceStates, on: bool) -> Vec<Command> {
        let current = match states.get(Capability::Brightness) {
            Some(State::Brightness(level)) if on => f64::from(level.get()),
            _ => 0.0,
        };
        let given = [("brightness", 2.55), ("brightness_pct", 1.0)];
        let given = given.into_iter().find_map(|(name, most)| Some(self.number(name)? / most));
        let step = [("brightness_step", 2.55), ("brightness_step_pct", 1.0)];
        let step = step.into_iter().find_map(|(name, most)| Some(self.number(name)? / most));
        let level = given.or(step.map(|step| current + step)).map(|level| {
            // Le plus petit niveau éclaire encore.
            percent(if level > 0.0 { level.clamp(1.0, 100.0) } else { 0.0 }).unwrap_or(Percent::MIN)
        });
        if level == Some(Percent::MIN) {
            return vec![Command::SetPower(false)];
        }
        let mut commands = Vec::new();
        // Régler la luminosité allume déjà.
        commands.extend(level.map(Command::SetBrightness).or((!on).then_some(Command::SetPower(true))));
        if let Some(color) = self.color() {
            commands.push(Command::SetColor(color));
        } else if let Some(mired) = self.warmth() {
            commands.push(Command::SetColorTemperature(mired));
        }
        // Rien à changer : l'ordre part quand même, pour que l'appareil réponde.
        if commands.is_empty() {
            commands.push(Command::SetPower(true));
        }
        commands
    }

    fn color(&self) -> Option<Color> {
        if let Some(name) = self.data.get("color_name") {
            return named(bare(name));
        }
        if let [hue, saturation] = self.numbers("hs_color").as_slice() {
            let hue = Hue::try_from((hue.round() as i64).rem_euclid(360)).ok()?;
            return Some(Color { hue, saturation: percent(*saturation)? });
        }
        let written =
            ["rgb_color", "rgbw_color", "rgbww_color"].into_iter().find(|name| self.data.contains_key(*name))?;
        let parts = self.numbers(written);
        Color::from_rgb(parts.first_chunk().copied()?)
    }

    fn warmth(&self) -> Option<Mired> {
        let kelvins = self.number("color_temp_kelvin").or(self.number("kelvin")).filter(|kelvins| *kelvins > 0.0);
        let mired = kelvins.map(|kelvins| 1_000_000.0 / kelvins).or(self.number("color_temp"))?;
        Mired::try_from((mired.round() as i64).clamp(Mired::MIN.get().into(), Mired::MAX.get().into())).ok()
    }

    fn number(&self, name: &str) -> Option<f64> {
        number(self.data.get(name)?)
    }

    /// Une liste, écrite « [255, 0, 0] », « (255, 0, 0) » ou « 255,0,0 ».
    fn numbers(&self, name: &str) -> Vec<f64> {
        let written = self.data.get(name).map_or("", String::as_str);
        let numbers: Option<Vec<_>> = written.split(',').map(number).collect();
        numbers.unwrap_or_default()
    }
}

/// Un mot sans les signes qui l'entourent dans une liste.
fn bare(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || "[]()'\"".contains(c))
}

fn number(text: &str) -> Option<f64> {
    bare(text).parse().ok().filter(|number: &f64| number.is_finite())
}

fn percent(value: f64) -> Option<Percent> {
    Percent::try_from(value.round() as i64).ok()
}

/// Remplace chaque `{{ nom }}` par sa variable. Un vrai calcul de Home Assistant
/// n'est pas compris.
fn filled(template: &str, variables: &BTreeMap<String, String>) -> Option<String> {
    let mut parts = template.split("{{");
    let mut filled = parts.next()?.to_owned();
    for part in parts {
        let (inside, after) = part.split_once("}}")?;
        let mut words = inside.trim().trim_matches(['(', ')']).split('|').map(str::trim);
        let value = variables.get(words.next()?)?;
        let mut value = value.clone();
        for filter in words {
            match filter {
                "int" | "round" => {
                    let number = number(&value)?;
                    value = format!("{:.0}", if filter == "int" { number.trunc() } else { number.round() });
                }
                "float" | "string" => {}
                _ => return None,
            }
        }
        filled += &value;
        filled += after;
    }
    (!filled.contains("{%")).then_some(filled)
}

fn named(name: &str) -> Option<Color> {
    let (hue, saturation) = match name {
        "white" => (0, 0),
        "red" => (0, 100),
        "orange" => (39, 100),
        "gold" => (51, 100),
        "yellow" => (60, 100),
        "lime" | "green" => (120, 100),
        "turquoise" => (174, 71),
        "cyan" | "aqua" => (180, 100),
        "blue" => (240, 100),
        "purple" | "magenta" | "fuchsia" => (300, 100),
        "violet" => (300, 45),
        "pink" => (350, 25),
        _ => return None,
    };
    Some(Color { hue: Hue::new(hue).ok()?, saturation: Percent::new(saturation).ok()? })
}

/// Une valeur de la maison, écrite comme Home Assistant l'écrirait. `None` si
/// l'appareil ne l'a pas.
pub(crate) fn written(name: &str, attribute: &str, states: &DeviceStates) -> Option<String> {
    use Capability as C;
    let round = |value: f64| format!("{value:.0}");
    let tenths = |value: i16| format!("{:.1}", f64::from(value) / 10.0);
    let get = |capability| states.get(capability);
    match attribute {
        "" => Some(main(name, states).map_or_else(|| "unknown".into(), plain)),
        "brightness" => match get(C::Brightness)? {
            State::Brightness(level) => Some(round(f64::from(level.get()) * 255.0 / 100.0)),
            _ => None,
        },
        "rgb_color" => match get(C::Color)? {
            State::Color(color) => {
                let [red, green, blue] = color.to_rgb().map(|part| round(part * 255.0));
                Some(format!("({red}, {green}, {blue})"))
            }
            _ => None,
        },
        "hs_color" => match get(C::Color)? {
            State::Color(Color { hue, saturation }) => Some(format!("({}.0, {}.0)", hue.get(), saturation.get())),
            _ => None,
        },
        "color_temp" | "color_temp_kelvin" => match get(C::ColorTemperature)? {
            State::ColorTemperature(mired) if attribute == "color_temp" => Some(mired.get().to_string()),
            State::ColorTemperature(mired) => Some(round(1_000_000.0 / f64::from(mired.get()))),
            _ => None,
        },
        "current_position" => get(C::CoverPosition).map(plain_number),
        "current_temperature" => match get(C::Temperature)? {
            State::Temperature(degrees) => Some(tenths(degrees.get())),
            _ => None,
        },
        "temperature" => match get(C::TargetTemperature)? {
            State::TargetTemperature(degrees) => Some(tenths(degrees.get())),
            _ => None,
        },
        _ => None,
    }
}

/// La valeur principale, selon la sorte d'entité et les mots de son nom.
fn main(name: &str, states: &DeviceStates) -> Option<State> {
    use Capability as C;
    let (domain, name) = name.split_once('.').unwrap_or_default();
    let says = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let hinted = [
        (C::Humidity, says(&["humid"])),
        (C::Battery, says(&["batter", "pile"])),
        (C::Consumption, says(&["power", "watt", "puissance", "conso"])),
        (C::Illuminance, says(&["lux", "illumin", "eclair"])),
    ];
    let hinted = hinted.into_iter().filter(|(_, said)| *said).map(|(capability, _)| capability);
    let measures = [C::Temperature, C::Humidity, C::Consumption, C::Illuminance, C::Battery];
    let detectors = [C::Occupancy, C::Contact, C::Smoke, C::CarbonMonoxide, C::WaterLeak];
    let controls = [C::Power, C::CoverPosition, C::Lock, C::HeatingMode, C::Vacuum];
    let order: Vec<_> = match domain {
        "sensor" => hinted.chain(measures).collect(),
        "binary_sensor" => detectors.into_iter().chain(controls).collect(),
        "climate" => vec![C::HeatingMode],
        _ => controls.into_iter().chain(detectors).chain(measures).collect(),
    };
    order.into_iter().find_map(|capability| states.get(capability))
}

/// L'état d'une entité, en un mot.
fn plain(state: State) -> String {
    let word = match state {
        State::Power(on) | State::Occupancy(on) | State::Contact(on) => {
            if on {
                "on"
            } else {
                "off"
            }
        }
        State::Smoke(on) | State::CarbonMonoxide(on) | State::WaterLeak(on) => {
            if on {
                "on"
            } else {
                "off"
            }
        }
        State::CoverPosition(open) => {
            if open > Percent::MIN {
                "open"
            } else {
                "closed"
            }
        }
        State::Lock(locked) => {
            if locked {
                "locked"
            } else {
                "unlocked"
            }
        }
        State::HeatingMode(HeatingMode::Off) => "off",
        State::HeatingMode(HeatingMode::Heat) => "heat",
        State::HeatingMode(HeatingMode::Auto) => "auto",
        State::Vacuum(vacuum) => match vacuum {
            Vacuum::Docked => "docked",
            Vacuum::Cleaning => "cleaning",
            Vacuum::Paused => "paused",
            Vacuum::Returning => "returning",
            Vacuum::Stuck => "error",
        },
        state => return plain_number(state),
    };
    word.into()
}

fn plain_number(state: State) -> String {
    match state {
        State::Temperature(value) | State::TargetTemperature(value) => format!("{:.1}", f64::from(value.get()) / 10.0),
        State::Brightness(value) | State::CoverPosition(value) | State::Humidity(value) | State::Battery(value) => {
            value.get().to_string()
        }
        State::Illuminance(value) => value.get().to_string(),
        State::Consumption(value) => value.get().to_string(),
        _ => "unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Writer;

    fn percent(value: u8) -> Percent {
        Percent::new(value).unwrap()
    }

    fn color(hue: u16, saturation: u8) -> Color {
        Color { hue: Hue::new(hue).unwrap(), saturation: percent(saturation) }
    }

    /// L'action telle qu'un appareil l'écrit. Un nom en « ? » est un modèle, en
    /// « $ » une variable.
    fn action(name: &str, data: &[(&str, &str)]) -> Result<Action, String> {
        let mut message = Writer::default().text(1, name).done();
        for (key, value) in data {
            let (field, key) = match key.split_at(1) {
                ("?", key) => (3, key),
                ("$", key) => (4, key),
                _ => (2, *key),
            };
            let pair = Writer::default().text(1, key).text(2, value).done();
            message.push(field << 3 | 2);
            message.push(pair.len() as u8);
            message.extend(pair);
        }
        Action::read(&message).unwrap()
    }

    fn states(all: &[State]) -> DeviceStates {
        let mut states = DeviceStates::default();
        for state in all {
            states.set(*state);
        }
        states
    }

    #[test]
    fn a_screen_turns_lights_on_and_off() {
        let (off, on) = (states(&[State::Power(false)]), states(&[State::Power(true), State::Brightness(percent(40))]));
        let run = |name: &str, data: &[(&str, &str)], states| action(name, data).unwrap().commands(states);
        use Command::*;
        assert_eq!(run("light.toggle", &[], &off), Some(vec![SetPower(true)]));
        assert_eq!(run("switch.toggle", &[], &on), Some(vec![SetPower(false)]));
        assert_eq!(run("homeassistant.turn_off", &[], &off), Some(vec![SetPower(false)]));
        assert_eq!(run("light.turn_on", &[("brightness", "128")], &off), Some(vec![SetBrightness(percent(50))]));
        assert_eq!(
            run("light.turn_on", &[("brightness_step_pct", "-10")], &on),
            Some(vec![SetBrightness(percent(30))])
        );
        assert_eq!(run("light.turn_on", &[("brightness_pct", "0")], &on), Some(vec![SetPower(false)]));
        let red = SetColor(color(0, 100));
        assert_eq!(run("light.turn_on", &[("rgb_color", "[255, 0, 0]")], &on), Some(vec![red]));
        assert_eq!(run("light.turn_on", &[("rgb_color", "(255,0,0)")], &off), Some(vec![SetPower(true), red]));
        assert_eq!(run("light.turn_on", &[("hs_color", "0, 100")], &on), Some(vec![red]));
        assert_eq!(run("light.turn_on", &[("color_name", "red")], &on), Some(vec![red]));
        let warm = SetColorTemperature(Mired::new(370).unwrap());
        assert_eq!(run("light.turn_on", &[("color_temp_kelvin", "2700")], &on), Some(vec![warm]));
        for unknown in ["lock.unlock", "scene.turn_on", "light.explode", "light", "media_player.play"] {
            assert_eq!(run(unknown, &[], &on), None, "{unknown}");
        }
        // Une couleur illisible n'empêche pas d'allumer.
        assert_eq!(run("light.turn_on", &[("rgb_color", "rouge")], &off), Some(vec![SetPower(true)]));
    }

    #[test]
    fn simple_templates_are_filled() {
        let data = [("?rgb_color", "[{{ red }}, {{ (green|int) }}, 0]"), ("$red", "255"), ("$green", "127.9")];
        let action = action("light.turn_on", &data).unwrap();
        assert_eq!(action.data["rgb_color"], "[255, 127, 0]");
        for wrong in ["{{ states('light.a') }}", "{{ red", "{% if x %}1{% endif %}", "{{ red | sort }}"] {
            assert!(
                super::tests::action("light.turn_on", &[("?brightness", wrong), ("$red", "1")]).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn every_target_is_found() {
        let targets = |written: &str| action("light.turn_on", &[("entity_id", written)]).unwrap().targets();
        assert_eq!(targets("light.salon"), ["light.salon"]);
        assert_eq!(targets("['light.a', \"switch.b\"]"), ["light.a", "switch.b"]);
        assert!(targets("salon").is_empty() && targets("light.").is_empty() && targets("light.É").is_empty());
    }

    #[test]
    fn values_are_written_like_home_assistant() {
        let lamp = states(&[State::Power(true), State::Brightness(percent(50)), State::Color(color(30, 100))]);
        let read = |name: &str, attribute: &str, states: &DeviceStates| written(name, attribute, states);
        assert_eq!(read("light.salon", "", &lamp).unwrap(), "on");
        assert_eq!(read("light.salon", "brightness", &lamp).unwrap(), "128");
        assert_eq!(read("light.salon", "rgb_color", &lamp).unwrap(), "(255, 128, 0)");
        assert_eq!(read("light.salon", "color_temp", &lamp), None);
        let climate = states(&[
            State::Temperature(Celsius::new(214).unwrap()),
            State::Humidity(percent(48)),
            State::Occupancy(true),
        ]);
        assert_eq!(read("sensor.salon_temperature", "", &climate).unwrap(), "21.4");
        assert_eq!(read("sensor.salon_humidity", "", &climate).unwrap(), "48");
        assert_eq!(read("binary_sensor.salon", "", &climate).unwrap(), "on");
        assert_eq!(read("light.salon", "", &DeviceStates::default()).unwrap(), "unknown");
    }
}
