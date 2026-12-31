//! Traduit une entité ESPHome vers le modèle.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use rusty_home_model::{
    Capability, Celsius, Color, Command, Device, DeviceId, HeatingMode, Lux, Mired, Percent, State, Thermostat, Watts,
};
use serde::{Deserialize, Serialize};

use crate::wire::{Value, Writer, fields};

/// Les parties d'un mode de couleur d'ESPHome, en bits.
const DIMS: u64 = 2;
const WHITE: u64 = 4;
const WARMTH: u64 = 8;
const COLD_WARM: u64 = 16;
const RGB: u64 = 32;
/// Couleur et luminosité, sans blanc.
const ONLY_RGB: u64 = 35;

/// Ce que l'hôte accepte pour un nom, en octets.
const NAME_MAX: usize = 200;

/// Ce qu'une entité sait faire. Gardé dans la mémoire de l'extension : une
/// maison qui démarre connaît ainsi un appareil encore éteint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Switch,
    Fan,
    Light {
        /// Les modes de couleur acceptés.
        modes: Vec<u64>,
        /// Le blanc le plus froid et le plus chaud.
        whites: Option<(Mired, Mired)>,
    },
    Cover {
        /// Il s'arrête à mi-course.
        partial: bool,
    },
    Climate {
        thermostat: Thermostat,
        measures: bool,
        tells_heating: bool,
    },
    Lock,
    /// Une valeur vraie ou fausse.
    Detector(Capability),
    Sensor {
        capability: Capability,
        fahrenheit: bool,
        kilo: bool,
    },
}

/// Une entité, telle que l'appareil la décrit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entity {
    /// Son numéro, tiré de son nom : deux entités de sortes différentes peuvent
    /// partager le même.
    pub key: u32,
    /// L'appareil secondaire qui la porte, ou zéro.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub part: u32,
    pub name: String,
    pub kind: Kind,
}

fn is_zero(part: &u32) -> bool {
    *part == 0
}

/// Où une entité écrit ce qui est commun à toutes.
struct Common {
    disabled: u32,
    category: u32,
    part: u32,
}

/// Un champ d'un message, ou zéro s'il est absent.
fn field<'a>(fields: &[(u32, Value<'a>)], wanted: u32) -> Value<'a> {
    fields.iter().rfind(|(field, _)| *field == wanted).map_or(Value::Number(0), |(_, value)| *value)
}

/// Les entiers d'une liste, écrits ensemble ou un par un.
fn numbers(fields: &[(u32, Value<'_>)], wanted: u32) -> Vec<u64> {
    let mut numbers = Vec::new();
    for (_, value) in fields.iter().filter(|(field, _)| *field == wanted) {
        match value {
            Value::Number(number) => numbers.push(*number),
            &Value::Bytes(mut packed) => {
                while let Some((number, rest)) = crate::wire::varint(packed) {
                    numbers.push(number);
                    packed = rest;
                }
            }
            Value::Fixed(_) => {}
        }
    }
    numbers
}

impl Entity {
    /// Lit une description. Rien pour une entité que le modèle ne connaît pas,
    /// ou que l'appareil range dans ses réglages et ses diagnostics.
    pub fn read(kind: u32, payload: &[u8]) -> Option<Self> {
        let fields = fields(payload)?;
        let get = |wanted| field(&fields, wanted);
        let (kind, common) = match kind {
            12 => (Kind::Detector(detector(&get(5).text())?), Common { disabled: 7, category: 9, part: 10 }),
            13 => (Kind::Cover { partial: get(6).is_true() }, Common { disabled: 9, category: 11, part: 13 }),
            14 => (Kind::Fan, Common { disabled: 9, category: 11, part: 13 }),
            15 => {
                let modes = numbers(&fields, 12);
                let warm = modes.iter().any(|mode| mode & (WARMTH | COLD_WARM) != 0);
                let whites = warm.then(|| (mired(get(9).float()), mired(get(10).float())));
                let whites = whites.filter(|(coldest, warmest)| coldest < warmest);
                (Kind::Light { modes, whites }, Common { disabled: 13, category: 15, part: 16 })
            }
            16 => {
                let unit = get(6).text();
                let capability = measure(&get(9).text(), &unit)?;
                let (fahrenheit, kilo) = (unit == "°F", unit == "kW");
                (Kind::Sensor { capability, fahrenheit, kilo }, Common { disabled: 12, category: 13, part: 14 })
            }
            17 => (Kind::Switch, Common { disabled: 7, category: 8, part: 10 }),
            46 => {
                let modes: BTreeSet<_> = numbers(&fields, 7).into_iter().filter_map(heating_mode).collect();
                // Une climatisation seule ne chauffe pas : le modèle ne la connaît pas.
                if !modes.contains(&HeatingMode::Heat) || get(6).is_true() {
                    return None;
                }
                let limit = |degrees: f64, usual| celsius(degrees).or(Celsius::new(usual).ok());
                let step = NonZeroU16::new((get(10).float() * 10.0).round() as u16).or(NonZeroU16::new(5))?;
                // Un seul mode ne laisse aucun choix.
                let modes = if modes.len() > 1 { modes } else { BTreeSet::new() };
                let thermostat =
                    Thermostat::new(limit(get(8).float(), 70)?, limit(get(9).float(), 300)?, step, modes).ok()?;
                // Avant 2025, chaque possibilité avait son champ. Depuis, elles sont des bits.
                let has = |old, bit| get(old).is_true() || get(27).number() & bit != 0;
                let kind = Kind::Climate { thermostat, measures: has(5, 1), tells_heating: has(12, 1 << 5) };
                (kind, Common { disabled: 18, category: 20, part: 26 })
            }
            58 => (Kind::Lock, Common { disabled: 6, category: 7, part: 12 }),
            _ => return None,
        };
        if get(common.disabled).is_true() || get(common.category).number() != 0 {
            return None;
        }
        let part = u32::try_from(get(common.part).number()).ok()?;
        Some(Self { key: get(2).fixed(), part, name: get(3).text(), kind })
    }

    /// Ce qu'elle apporte au modèle.
    pub fn capabilities(&self) -> BTreeSet<Capability> {
        use Capability as C;
        match &self.kind {
            Kind::Switch | Kind::Fan => [C::Power].into(),
            Kind::Light { modes, whites } => {
                let any = |part| modes.iter().any(|mode| mode & part != 0);
                let parts = [
                    (C::Power, true),
                    (C::Brightness, any(DIMS)),
                    (C::ColorTemperature, whites.is_some()),
                    (C::Color, any(RGB)),
                ];
                parts.into_iter().filter_map(|(capability, has)| has.then_some(capability)).collect()
            }
            Kind::Cover { .. } => [C::CoverPosition].into(),
            Kind::Climate { thermostat, measures, tells_heating } => {
                let parts = [
                    (C::TargetTemperature, true),
                    (C::HeatingMode, !thermostat.modes().is_empty()),
                    (C::Temperature, *measures),
                    (C::Heating, *tells_heating),
                ];
                parts.into_iter().filter_map(|(capability, has)| has.then_some(capability)).collect()
            }
            Kind::Lock => [C::Lock, C::LockJammed].into(),
            Kind::Detector(capability) | Kind::Sensor { capability, .. } => [*capability].into(),
        }
    }

    /// Une mesure, sans rien à commander.
    fn is_measure(&self) -> bool {
        matches!(self.kind, Kind::Detector(_) | Kind::Sensor { .. })
    }

    /// Le numéro du message qui donne ses valeurs. Il distingue aussi sa sorte.
    pub fn state_kind(&self) -> u32 {
        match self.kind {
            Kind::Detector(_) => 21,
            Kind::Cover { .. } => 22,
            Kind::Fan => 23,
            Kind::Light { .. } => 24,
            Kind::Sensor { .. } => 25,
            Kind::Switch => 26,
            Kind::Climate { .. } => 47,
            Kind::Lock => 59,
        }
    }

    /// Le champ de ce message qui nomme l'appareil secondaire.
    pub fn state_part(&self) -> u32 {
        match self.kind {
            Kind::Switch | Kind::Lock => 3,
            Kind::Detector(_) | Kind::Sensor { .. } => 4,
            Kind::Cover { .. } => 6,
            Kind::Fan => 8,
            Kind::Light { .. } => 14,
            Kind::Climate { .. } => 16,
        }
    }

    /// Lit ses valeurs. Une valeur absente ou impossible est ignorée.
    pub fn states(&self, fields: &[(u32, Value<'_>)]) -> Vec<State> {
        let get = |wanted| field(fields, wanted);
        let states = match &self.kind {
            Kind::Detector(_) | Kind::Sensor { .. } if get(3).is_true() => return Vec::new(),
            Kind::Switch if get(4).is_true() => return Vec::new(),
            Kind::Climate { .. } if get(17).is_true() => return Vec::new(),
            Kind::Switch | Kind::Fan => vec![Some(State::Power(get(2).is_true()))],
            Kind::Light { .. } => {
                let mode = get(11).number();
                let colored = mode & RGB != 0 && get(10).float() > 0.0;
                let rgb = [4, 5, 6].map(|part| get(part).float());
                let warmth = Some(get(8).float()).filter(|mireds| *mireds > 0.0 && mode & (WARMTH | COLD_WARM) != 0);
                vec![
                    Some(State::Power(get(2).is_true())),
                    level(get(3).float()).map(State::Brightness),
                    // En couleur, la lampe garde un ancien blanc qui n'éclaire pas.
                    warmth.filter(|_| !colored).map(|mireds| State::ColorTemperature(mired(mireds))),
                    if colored { Color::from_rgb(rgb) } else { (mode != 0).then_some(Color::WHITE) }.map(State::Color),
                ]
            }
            Kind::Cover { .. } => vec![percent(get(3).float() * 100.0).map(State::CoverPosition)],
            Kind::Climate { .. } => vec![
                celsius(get(4).float()).map(State::TargetTemperature),
                heating_mode(get(2).number()).map(State::HeatingMode),
                celsius(get(3).float()).map(State::Temperature),
                Some(State::Heating(get(8).number() == 3)),
            ],
            Kind::Lock => {
                let state = get(2).number();
                let locked = match state {
                    1 => Some(true),
                    2 | 7 => Some(false),
                    // Entre deux positions, la serrure n'est ni ouverte ni fermée.
                    _ => None,
                };
                vec![locked.map(State::Lock), Some(State::LockJammed(state == 3))]
            }
            Kind::Detector(capability) => {
                let on = get(2).is_true();
                vec![match capability {
                    Capability::Occupancy => Some(State::Occupancy(on)),
                    Capability::Contact => Some(State::Contact(on)),
                    Capability::Smoke => Some(State::Smoke(on)),
                    Capability::CarbonMonoxide => Some(State::CarbonMonoxide(on)),
                    Capability::WaterLeak => Some(State::WaterLeak(on)),
                    _ => None,
                }]
            }
            Kind::Sensor { capability, fahrenheit, kilo } => {
                let value = get(2).float();
                if !value.is_finite() {
                    return Vec::new();
                }
                vec![match capability {
                    Capability::Temperature => {
                        celsius(if *fahrenheit { (value - 32.0) / 1.8 } else { value }).map(State::Temperature)
                    }
                    Capability::Humidity => percent(value).map(State::Humidity),
                    Capability::Battery => percent(value).map(State::Battery),
                    Capability::Illuminance => Lux::try_from(value.round() as i64).ok().map(State::Illuminance),
                    // Un panneau solaire peut rendre du courant : ce n'est pas une consommation.
                    Capability::Consumption => {
                        let watts = if *kilo { value * 1000.0 } else { value };
                        Watts::try_from(watts.round().max(0.0) as i64).ok().map(State::Consumption)
                    }
                    _ => None,
                }]
            }
        };
        let own = self.capabilities();
        states.into_iter().flatten().filter(|state| own.contains(&state.capability())).collect()
    }

    /// Le message à envoyer, et la valeur attendue en retour.
    pub fn prepare(&self, command: Command) -> Option<(u32, Vec<u8>, State)> {
        // Une luminosité nulle éteint la lampe, qui garde son dernier réglage.
        let command = if command == Command::SetBrightness(Percent::MIN) { Command::SetPower(false) } else { command };
        let start = Writer::default().fixed(1, self.key);
        let (kind, part, message, expected) = match (&self.kind, command) {
            (Kind::Switch, Command::SetPower(on)) => (33, 3, start.number(2, on), State::Power(on)),
            (Kind::Fan, Command::SetPower(on)) => (31, 14, start.number(2, true).number(3, on), State::Power(on)),
            (Kind::Light { .. }, Command::SetPower(on)) => {
                (32, 28, start.number(2, true).number(3, on), State::Power(on))
            }
            (Kind::Light { .. }, Command::SetBrightness(value)) => {
                let on = start.number(2, true).number(3, true);
                let message = on.number(4, true).float(5, f64::from(value.get()) / 100.0);
                (32, 28, message, State::Brightness(value))
            }
            (Kind::Light { modes, .. }, Command::SetColor(color)) => {
                let has = |wanted| modes.contains(&wanted);
                let mode = if has(ONLY_RGB) { ONLY_RGB } else { *modes.iter().find(|mode| *mode & RGB != 0)? };
                let [red, green, blue] = color.to_rgb();
                let mut message = start.number(22, true).number(23, mode).number(20, true).float(21, 1.0);
                message = message.number(6, true).float(7, red).float(8, green).float(9, blue);
                // Les blancs restent sinon allumés sous la couleur.
                if mode & WHITE != 0 {
                    message = message.number(10, true).float(11, 0.0);
                }
                if mode & COLD_WARM != 0 {
                    message = message.number(24, true).float(25, 0.0).number(26, true).float(27, 0.0);
                }
                (32, 28, message, State::Color(color))
            }
            (Kind::Light { modes, whites: Some((coldest, warmest)) }, Command::SetColorTemperature(wanted)) => {
                // Chaque lampe a ses limites, et les atteint sans dire qu'elle a arrondi.
                let wanted = wanted.clamp(*coldest, *warmest);
                let warm = modes.iter().filter(|mode| *mode & (WARMTH | COLD_WARM) != 0);
                // Le mode le plus simple, sans couleur s'il existe.
                let mode = *warm.min()?;
                let mut message = start.number(22, true).number(23, mode);
                message = message.number(12, true).float(13, wanted.get().into());
                if mode & RGB != 0 {
                    message = message.number(20, true).float(21, 0.0);
                }
                (32, 28, message, State::ColorTemperature(wanted))
            }
            (Kind::Cover { partial }, Command::SetCoverPosition(open)) => {
                // Sans position, il ne connaît que ses deux bouts.
                let whole = if open.get() >= 50 { Percent::MAX } else { Percent::MIN };
                let open = if *partial { open } else { whole };
                let message = start.number(4, true).float(5, f64::from(open.get()) / 100.0);
                (30, 9, message, State::CoverPosition(open))
            }
            (Kind::Climate { .. }, Command::SetTargetTemperature(target)) => {
                let message = start.number(4, true).float(5, f64::from(target.get()) / 10.0);
                (48, 24, message, State::TargetTemperature(target))
            }
            (Kind::Climate { .. }, Command::SetHeatingMode(mode)) => {
                (48, 24, start.number(2, true).number(3, heating_mode_number(mode)), State::HeatingMode(mode))
            }
            (Kind::Lock, Command::SetLock(locked)) => (60, 5, start.number(2, locked), State::Lock(locked)),
            _ => return None,
        };
        Some((kind, message.number(part, self.part).done(), expected))
    }
}

/// Un appareil du modèle, et les entités qui le font.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unit {
    pub device: Device,
    /// Leur place dans la liste des entités.
    pub entities: Vec<usize>,
}

/// Les appareils du modèle. Chaque lampe ou prise en est un. Les mesures sont
/// réunies en un seul, sauf si deux d'entre elles sont de la même sorte.
pub(crate) fn units(address: &str, board: &str, parts: &BTreeMap<u32, String>, entities: &[Entity]) -> Vec<Unit> {
    let owner = |part: u32| parts.get(&part).map_or(board, String::as_str);
    let alike = |entity: &Entity| {
        let same = |other: &&Entity| {
            other.is_measure() && other.part == entity.part && other.capabilities() == entity.capabilities()
        };
        entities.iter().filter(same).count()
    };
    let mut units: Vec<Unit> = Vec::new();
    for (at, entity) in entities.iter().enumerate() {
        let part = if entity.part == 0 { String::new() } else { format!(".{}", entity.part) };
        let together = entity.is_measure() && alike(entity) == 1;
        let (id, name) = if together {
            (format!("esphome:{address}/mesures{part}"), owner(entity.part).to_owned())
        } else {
            let name = format!("{} {}", owner(entity.part), entity.name);
            (format!("esphome:{address}/{}-{:08x}{part}", entity.state_kind(), entity.key), name)
        };
        if let Some(unit) = units.iter_mut().find(|unit| unit.device.id.as_str() == id) {
            // Deux entités du même numéro ne peuvent pas être distinguées.
            if together {
                unit.device.capabilities.extend(entity.capabilities());
                unit.entities.push(at);
            }
            continue;
        }
        let Ok(id) = DeviceId::new(id) else { continue };
        let thermostat =
            if let Kind::Climate { thermostat, .. } = &entity.kind { Some(thermostat.clone()) } else { None };
        let device = Device {
            id,
            name: shortened(name.trim(), NAME_MAX),
            placement: None,
            capabilities: entity.capabilities(),
            thermostat,
            actions: BTreeSet::new(),
        };
        units.push(Unit { device, entities: vec![at] });
    }
    units
}

/// Coupe un texte à cette taille en octets, entre deux lettres.
pub(crate) fn shortened(text: &str, most: usize) -> String {
    text[..text.floor_char_boundary(most)].to_owned()
}

fn detector(class: &str) -> Option<Capability> {
    Some(match class {
        "motion" | "occupancy" | "presence" | "moving" => Capability::Occupancy,
        "door" | "window" | "garage_door" | "opening" => Capability::Contact,
        "smoke" => Capability::Smoke,
        "carbon_monoxide" => Capability::CarbonMonoxide,
        "moisture" => Capability::WaterLeak,
        _ => return None,
    })
}

/// Beaucoup de fichiers n'écrivent pas la sorte d'une mesure : son unité suffit
/// souvent.
fn measure(class: &str, unit: &str) -> Option<Capability> {
    Some(match (class, unit) {
        ("temperature" | "", "°C" | "°F") => Capability::Temperature,
        ("humidity", "%") => Capability::Humidity,
        ("battery", "%") => Capability::Battery,
        ("illuminance" | "", "lx") => Capability::Illuminance,
        ("power" | "", "W" | "kW") => Capability::Consumption,
        _ => return None,
    })
}

fn heating_mode(mode: u64) -> Option<HeatingMode> {
    match mode {
        0 => Some(HeatingMode::Off),
        3 => Some(HeatingMode::Heat),
        6 => Some(HeatingMode::Auto),
        _ => None,
    }
}

fn heating_mode_number(mode: HeatingMode) -> u32 {
    match mode {
        HeatingMode::Off => 0,
        HeatingMode::Heat => 3,
        HeatingMode::Auto => 6,
    }
}

/// Le plus petit niveau éclaire encore : il ne devient pas 0 %.
fn level(part: f64) -> Option<Percent> {
    percent((part * 100.0).max(if part > 0.0 { 1.0 } else { 0.0 }))
}

fn percent(value: f64) -> Option<Percent> {
    if value.is_finite() { Percent::try_from(value.round() as i64).ok() } else { None }
}

fn celsius(degrees: f64) -> Option<Celsius> {
    if degrees.is_finite() { Celsius::try_from((degrees * 10.0).round() as i64).ok() } else { None }
}

/// Le blanc le plus proche que le modèle connaît.
fn mired(value: f64) -> Mired {
    let within = value.round().clamp(Mired::MIN.get().into(), Mired::MAX.get().into());
    Mired::new(within as u16).unwrap_or(Mired::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(modes: &[u64]) -> Entity {
        let described = modes
            .iter()
            .fold(Writer::default().fixed(2, 7).text(3, "Lampe"), |described, mode| described.number(12, *mode));
        Entity::read(15, &described.float(9, 153.0).float(10, 370.0).done()).unwrap()
    }

    fn command(entity: &Entity, command: Command) -> (Vec<(u32, f64)>, State) {
        let (_, message, expected) = entity.prepare(command).unwrap();
        let read = fields(&message).unwrap();
        let value = |value| if let Value::Number(number) = value { number as f64 } else { value.float() };
        (read.into_iter().map(|(field, content)| (field, value(content))).collect(), expected)
    }

    #[test]
    fn lights_do_what_their_modes_allow() {
        use Capability as C;
        let known = |modes: &[u64]| light(modes).capabilities().into_iter().collect::<Vec<_>>();
        assert_eq!(known(&[1]), [C::Power]);
        assert_eq!(known(&[3]), [C::Power, C::Brightness]);
        assert_eq!(known(&[35]), [C::Power, C::Brightness, C::Color]);
        assert_eq!(known(&[35, 19]), [C::Power, C::Brightness, C::ColorTemperature, C::Color]);
    }

    #[test]
    fn a_color_leaves_the_white_and_back() {
        let lamp = light(&[35, 19]);
        let blue = Color { hue: rusty_home_model::Hue::new(240).unwrap(), saturation: Percent::MAX };
        let (sent, expected) = command(&lamp, Command::SetColor(blue));
        assert!(sent.contains(&(23, 35.0)) && sent.contains(&(9, 1.0)) && sent.contains(&(7, 0.0)));
        assert_eq!(expected, State::Color(blue));
        // Plus chaud que la lampe ne peut : elle s'arrête à sa limite.
        let (sent, expected) = command(&lamp, Command::SetColorTemperature(Mired::MAX));
        assert!(sent.contains(&(23, 19.0)) && sent.contains(&(13, 370.0)), "{sent:?}");
        assert_eq!(expected, State::ColorTemperature(Mired::new(370).unwrap()));

        let state = |mode: u32| {
            let state = Writer::default().fixed(1, 7).number(2, 1_u32).float(3, 0.002).float(6, 0.5).float(8, 250.0);
            state.float(10, 1.0).number(11, mode).done()
        };
        let read = |mode| lamp.states(&fields(&state(mode)).unwrap());
        let faint = State::Brightness(Percent::new(1).unwrap());
        assert_eq!(read(35), [State::Power(true), faint, State::Color(blue)]);
        let white = State::ColorTemperature(Mired::new(250).unwrap());
        assert_eq!(read(19), [State::Power(true), faint, white, State::Color(Color::WHITE)]);
    }

    #[test]
    fn measures_are_converted() {
        let sensor = |unit: &str| Entity::read(16, &Writer::default().text(6, unit).done());
        let read = |unit: &str, value| {
            let state = Writer::default().float(2, value).done();
            sensor(unit).unwrap().states(&fields(&state).unwrap())
        };
        assert_eq!(read("°C", 21.44), [State::Temperature(Celsius::new(214).unwrap())]);
        assert_eq!(read("°F", 68.0), [State::Temperature(Celsius::new(200).unwrap())]);
        assert_eq!(read("kW", 1.2), [State::Consumption(Watts::new(1200).unwrap())]);
        assert_eq!(read("W", -30.0), [State::Consumption(Watts::MIN)]);
        assert!(read("°C", f64::NAN).is_empty() && read("°C", 1e30).is_empty());
        assert!(sensor("dBm").is_none());
    }

    #[test]
    fn covers_and_heaters_are_understood() {
        let cover = |partial: bool| Entity::read(13, &Writer::default().number(6, partial).done()).unwrap();
        let half = Command::SetCoverPosition(Percent::new(50).unwrap());
        assert_eq!(command(&cover(true), half).1, half.target_state());
        assert_eq!(command(&cover(false), half).1, State::CoverPosition(Percent::MAX));

        let heater = Writer::default().number(5, 1_u32).number(7, 3_u32).number(7, 6_u32);
        let heater = heater.float(8, 7.0).float(9, 28.0).float(10, 0.5).done();
        let heater = Entity::read(46, &heater).unwrap();
        let Kind::Climate { thermostat, .. } = &heater.kind else { panic!() };
        assert_eq!(thermostat.range(), (Celsius::new(70).unwrap(), Celsius::new(280).unwrap()));
        let state = Writer::default().number(2, 3_u32).float(3, 19.5).float(4, 21.0).done();
        let states = heater.states(&fields(&state).unwrap());
        assert!(states.contains(&State::TargetTemperature(Celsius::new(210).unwrap())));
        assert!(states.contains(&State::HeatingMode(HeatingMode::Heat)));
        // Une climatisation qui ne chauffe pas n'a pas sa place dans le modèle.
        assert!(Entity::read(46, &Writer::default().number(7, 2_u32).done()).is_none());
    }
}
