//! Un appareil Tuya : ce que la maison en voit, et ce qu'elle peut lui demander.
//!
//! Un même appareil peut en donner plusieurs à la maison, comme une multiprise ou un
//! ventilateur avec sa lumière. Le premier garde l'identifiant et les mesures.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use genkano_model::{
    Capability, Celsius, Color, Command, Device, DeviceId, HeatingMode, Hue, Lux, Mired, Percent, State, Thermostat,
    Watts,
};
use serde_json::{Value, json};

use crate::product::{Kind, Product};

const COVERS: [&str; 3] = ["cl", "clkg", "jdcljqr"];
const HEATERS: [&str; 6] = ["wk", "wkf", "qn", "rs", "dbl", "mjj"];
const FANS: [&str; 2] = ["fs", "fsd"];
/// Une serrure, un coffre ou une porte de garage ne s'ouvre pas à distance par
/// erreur : leurs interrupteurs restent dans l'application. Ceux d'un détecteur, d'un
/// bouton ou d'un aspirateur ne sont pas des interrupteurs.
const CLOSED: [&str; 13] = [
    "ms",
    "jtmspro",
    "jtmsbh",
    "mk",
    "gyms",
    "hotelms",
    "photolock",
    "videolock",
    "bxx",
    "ckmkzq",
    "mcs",
    "wxkg",
    "sd",
];
const FAHRENHEIT: [&str; 4] = ["°f", "f", "fahrenheit", "℉"];
/// Les voies d'une multiprise ou d'un interrupteur.
const CHANNELS: usize = 8;
const CONTROLS: [[&str; 3]; 4] = [
    ["control", "percent_control", "percent_state"],
    ["control_2", "percent_control_2", "percent_state_2"],
    ["control_3", "percent_control_3", "percent_state_3"],
    ["mach_operate", "position", "position"],
];
const TEMPERATURES: [&str; 6] =
    ["va_temperature", "temp_current", "temp_indoor", "upper_temp", "temp_current_external", "temp_current_f"];
const HUMIDITIES: [&str; 4] = ["va_humidity", "humidity_value", "humidity_current", "humidity_indoor"];
const BATTERIES: [&str; 4] = ["battery_percentage", "va_battery", "battery", "residual_electricity"];
const LUMENS: [&str; 2] = ["bright_value", "illuminance_value"];
/// Ce qu'un détecteur annonce quand il voit quelque chose.
const FLAGS: [(Capability, &str, &[&str]); 8] = [
    (Capability::Contact, "doorcontact_state", &[]),
    (Capability::Occupancy, "pir", &["pir"]),
    (Capability::Occupancy, "presence_state", &["presence", "small_move", "large_move", "peaceful"]),
    (Capability::Smoke, "smoke_sensor_status", &["alarm"]),
    (Capability::Smoke, "smoke_sensor_state", &["1", "alarm"]),
    (Capability::CarbonMonoxide, "co_status", &["alarm"]),
    (Capability::CarbonMonoxide, "co_state", &["1", "alarm"]),
    (Capability::WaterLeak, "watersensor_state", &["1", "alarm"]),
];
/// Les autres valeurs que la maison comprend.
const OTHERS: [&str; 30] = [
    "switch",
    "fan_switch",
    "switch_led",
    "light",
    "floodlight_switch",
    "floodlight_lightness",
    "switch_controller",
    "bright_controller",
    "temp_controller",
    "bright_value_v2",
    "temp_value",
    "temp_value_v2",
    "colour_data",
    "colour_data_v2",
    "colour_data_hsv",
    "work_mode",
    "situation_set",
    "control_back_mode",
    "temp_set",
    "temp_set_f",
    "temp_unit_convert",
    "mode",
    "work_state",
    "valve_state",
    "cur_power",
    "battery_state",
    "status",
    "switch_led_1",
    "switch_led_2",
    "switch_led_3",
];

/// La maison comprend cette valeur. Les autres ne sont pas gardées.
pub(crate) fn is_useful(code: &str) -> bool {
    let numbered = |start: &str, most: usize| {
        code.strip_prefix(start).and_then(|end| end.parse().ok()).is_some_and(|end: usize| (1..=most).contains(&end))
    };
    OTHERS.contains(&code)
        || numbered("switch_", CHANNELS)
        || numbered("switch_usb", CHANNELS)
        || numbered("bright_value_", 3)
        || CONTROLS.as_flattened().contains(&code)
        || [&TEMPERATURES[..], &HUMIDITIES, &BATTERIES, &LUMENS].concat().contains(&code)
        || FLAGS.iter().any(|(_, flag, _)| *flag == code)
}

/// Les dernières valeurs d'un appareil, par leur nom.
pub(crate) type Values = BTreeMap<String, Value>;
/// Ce qu'une commande change, dans cet ordre.
pub(crate) type Changes = Vec<(String, Value)>;

/// Ce qui fait la lumière d'une lampe.
#[derive(Debug, Clone, PartialEq)]
struct Lamp {
    switch: String,
    bright: Option<String>,
    white: Option<String>,
    color: Option<String>,
    mode: Option<String>,
}

/// Une chose qu'un appareil sait faire ou mesurer.
#[derive(Debug, Clone, PartialEq)]
enum Feature {
    Power(String),
    Lamp(Lamp),
    Cover { control: Option<String>, set: Option<String>, seen: Option<String> },
    Target(String),
    Heater { switch: Option<String>, mode: Option<String>, heat: Option<String>, auto: Option<String> },
    Heating(String),
    Temperature(String),
    Humidity(String),
    Illuminance(String),
    Consumption(String),
    Battery(String),
    Flag(Capability, String, &'static [&'static str]),
}

/// Un appareil de la maison, parmi ceux que donne un appareil Tuya.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part {
    /// Ce qui le distingue des autres. Vide pour le premier.
    suffix: String,
    label: String,
    features: Vec<Feature>,
}

/// Une valeur ramenée dans les bornes de la maison.
fn whole(value: f64, min: i64, max: i64) -> Option<i64> {
    #[expect(clippy::cast_possible_truncation, reason = "ramené dans les bornes juste avant")]
    value.is_finite().then(|| value.round().clamp(min as f64, max as f64) as i64)
}

fn percent(ratio: f64) -> Option<Percent> {
    Percent::try_from(whole(ratio * 100.0, 0, 100)?).ok()
}

/// Un nombre, parfois écrit dans un texte.
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

/// Un texte, même si l'appareil a donné un nombre.
fn word(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// Un appareil Tuya à lire : son genre, son produit et ses valeurs.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) category: &'a str,
    pub(crate) product: &'a Product,
    pub(crate) values: &'a Values,
}

impl View<'_> {
    fn is_switch(&self, code: &str) -> bool {
        matches!(self.product.kind(code), Some(Kind::Switch)) && self.product.writes(code)
    }

    fn is_number(&self, code: &str) -> bool {
        matches!(self.product.kind(code), Some(Kind::Number { .. }))
    }

    /// Les choix d'une valeur, ou rien.
    fn choices(&self, code: &str) -> &[String] {
        if let Some(Kind::Choice(all)) = self.product.kind(code) { all } else { &[] }
    }

    /// Le premier nombre connu parmi ceux-ci.
    fn first(&self, codes: &[&str]) -> Option<String> {
        codes.iter().find(|code| self.is_number(code)).map(|code| (*code).to_owned())
    }

    fn lamp(&self, [switch, bright, white]: [&str; 3]) -> Option<Feature> {
        if !self.is_switch(switch) {
            return None;
        }
        let set = |codes: &[&str]| self.first(codes).filter(|code| self.product.writes(code));
        let newer = |code: &str| set(&[&format!("{code}_v2"), code]);
        let color = ["colour_data_v2", "colour_data", "colour_data_hsv"].into_iter().find(|code| {
            switch == "switch_led"
                && matches!(self.product.kind(code), Some(Kind::Color { .. }))
                && self.product.writes(code)
        });
        let mode = self.choices("work_mode").iter().any(|mode| mode == "white" || mode == "colour");
        Some(Feature::Lamp(Lamp {
            switch: switch.to_owned(),
            bright: newer(bright),
            white: newer(white),
            color: color.map(str::to_owned),
            mode: (mode && bright == "bright_value").then(|| "work_mode".to_owned()),
        }))
    }

    /// Tout ce qui se commande, du plus important au moins important.
    fn actuators(&self) -> Vec<(String, String, Feature)> {
        let mut all = Vec::new();
        let mut add = |code: &str, label: &str, feature: Option<Feature>| {
            all.extend(feature.map(|feature| (code.to_owned(), label.to_owned(), feature)));
        };
        if COVERS.contains(&self.category) {
            for (at, codes) in CONTROLS.iter().enumerate() {
                add(codes[0], &(at + 1).to_string(), self.cover(*codes));
            }
            return all;
        }
        if HEATERS.contains(&self.category) || CLOSED.contains(&self.category) {
            return all;
        }
        let power = |code: &str| self.is_switch(code).then(|| Feature::Power(code.to_owned()));
        if self.category == "fs" {
            let fan = power("switch").or_else(|| power("fan_switch"));
            add("fan_switch", "ventilateur", fan);
        }
        add("switch_led", "lumière", self.lamp(["switch_led", "bright_value", "temp_value"]));
        if FANS.contains(&self.category) || self.category == "sz" {
            add("light", "lumière", self.lamp(["light", "bright_value", "temp_value"]));
        }
        add("floodlight_switch", "projecteur", self.lamp(["floodlight_switch", "floodlight_lightness", ""]));
        let remote = self.lamp(["switch_controller", "bright_controller", "temp_controller"]);
        add("switch_controller", "lumière", remote);
        for at in 1..=3 {
            let (switch, bright) = (format!("switch_led_{at}"), format!("bright_value_{at}"));
            add(&switch, &at.to_string(), self.lamp([&switch, &bright, ""]));
        }
        if self.category == "fsd" {
            add("fan_switch", "ventilateur", power("fan_switch"));
        }
        if self.category != "fs" {
            add("switch", "général", power("switch"));
        }
        for at in 1..=CHANNELS {
            let code = format!("switch_{at}");
            add(&code, &at.to_string(), power(&code));
        }
        for at in 1..=CHANNELS {
            let code = format!("switch_usb{at}");
            add(&code, &format!("USB {at}"), power(&code));
        }
        all
    }

    fn cover(&self, [control, set, seen]: [&str; 3]) -> Option<Feature> {
        let moves = self.choices(control);
        let known = |one: &str| moves.iter().any(|known| known == one);
        let control = (self.product.writes(control) && (known("open") && known("close") || known("FZ") && known("ZZ")))
            .then(|| control.to_owned());
        let set = self.first(&[set]).filter(|set| self.product.writes(set));
        (control.is_some() || set.is_some()).then(|| Feature::Cover { control, set, seen: self.first(&[seen]) })
    }

    fn heater(&self) -> Vec<Feature> {
        let mut all = Vec::new();
        if let Some(target) = self.first(&["temp_set", "temp_set_f"]).filter(|code| self.product.writes(code)) {
            all.push(Feature::Target(target));
        }
        let choices = self.choices("mode");
        let known = |wanted: &[&str]| {
            wanted.iter().find(|wanted| choices.iter().any(|choice| choice == *wanted)).map(|found| (*found).to_owned())
        };
        let mode = self.product.writes("mode").then(|| "mode".to_owned());
        let heat = mode.as_ref().and_then(|_| known(&["manual", "heat", "hot"]));
        // « Automatique » est parfois le seul mode, et ne se distingue alors de rien.
        let auto = heat.as_ref().and_then(|_| known(&["auto", "program", "smart"]));
        let switch = self.is_switch("switch").then(|| "switch".to_owned());
        if switch.is_some() || auto.is_some() || (heat.is_some() && known(&["off"]).is_some()) {
            all.push(Feature::Heater { switch, mode, heat, auto });
        }
        let state = ["work_state", "valve_state"].into_iter().find(|code| !self.choices(code).is_empty());
        all.extend(state.map(|code| Feature::Heating(code.to_owned())));
        all
    }

    fn sensors(&self, lit: bool) -> Vec<Feature> {
        let mut all = Vec::new();
        all.extend(self.first(&TEMPERATURES).map(Feature::Temperature));
        all.extend(self.first(&HUMIDITIES).map(Feature::Humidity));
        // Le même nom sert à la luminosité d'une lampe.
        let light = self.first(&LUMENS).filter(|code| !lit && !self.product.writes(code));
        all.extend(light.map(Feature::Illuminance));
        all.extend(self.first(&["cur_power"]).map(Feature::Consumption));
        let level = self.first(&BATTERIES);
        let level = level.or_else(|| (!self.choices("battery_state").is_empty()).then(|| "battery_state".to_owned()));
        all.extend(level.map(Feature::Battery));
        let door = match self.category {
            "mcs" if self.product.kind("doorcontact_state").is_none() => Some(("switch", &[][..])),
            "mc" => Some(("status", &["open", "opened"][..])),
            _ => None,
        };
        let door = door.map(|(code, words)| (Capability::Contact, code, words));
        let mut seen = BTreeSet::new();
        for (capability, code, words) in FLAGS.into_iter().chain(door) {
            if self.product.kind(code).is_some() && seen.insert(capability) {
                all.push(Feature::Flag(capability, code.to_owned(), words));
            }
        }
        all
    }

    /// Les appareils que la maison reçoit.
    pub(crate) fn parts(&self) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        for (suffix, label, feature) in self.actuators() {
            let (suffix, label) = if parts.is_empty() { Default::default() } else { (suffix, label) };
            parts.push(Part { suffix, label, features: vec![feature] });
        }
        let lit = parts.iter().flat_map(|part| &part.features).any(|feature| matches!(feature, Feature::Lamp(_)));
        let mut rest = if HEATERS.contains(&self.category) { self.heater() } else { Vec::new() };
        rest.extend(self.sensors(lit));
        match parts.first_mut() {
            Some(first) => first.features.extend(rest),
            None if rest.is_empty() => {}
            None => parts.push(Part { suffix: String::new(), label: String::new(), features: rest }),
        }
        parts
    }

    fn value(&self, code: &str) -> Option<&Value> {
        self.values.get(code)
    }

    fn is_on(&self, code: &str) -> Option<bool> {
        self.value(code)?.as_bool()
    }

    fn says(&self, code: &str, wanted: &str) -> bool {
        self.value(code).is_some_and(|value| value == wanted)
    }

    /// Un nombre, dans son unité.
    fn scaled(&self, code: &str) -> Option<f64> {
        let Some(Kind::Number { scale, .. }) = self.product.kind(code) else { return None };
        Some(number(self.value(code)?)? / 10_f64.powi(i32::try_from(*scale).ok()?))
    }

    /// La place d'un nombre entre ses bornes, de 0 à 1.
    fn ratio(&self, code: &str) -> Option<f64> {
        let Some(Kind::Number { min, max, .. }) = self.product.kind(code) else { return None };
        Some((number(self.value(code)?)? - *min as f64) / (max - min) as f64)
    }

    /// Le nombre entier à écrire, sur un des crans de l'appareil.
    fn notch(&self, code: &str, raw: f64) -> Option<Value> {
        let Some(Kind::Number { min, max, step, .. }) = self.product.kind(code) else { return None };
        let steps = whole((raw - *min as f64) / *step as f64, 0, (max - min) / step)?;
        Some(json!(min + steps * step))
    }

    fn at_ratio(&self, code: &str, ratio: f64) -> Option<Value> {
        let Some(Kind::Number { min, max, .. }) = self.product.kind(code) else { return None };
        self.notch(code, *min as f64 + ratio * (max - min) as f64)
    }

    fn is_fahrenheit(&self, code: &str) -> bool {
        let Some(Kind::Number { unit, .. }) = self.product.kind(code) else { return false };
        FAHRENHEIT.contains(&unit.to_lowercase().as_str())
            || (unit.is_empty() && (code.ends_with("_f") || self.says("temp_unit_convert", "f")))
    }

    /// De l'unité de l'appareil en dixièmes de degré Celsius.
    fn celsius(&self, code: &str, degrees: f64) -> Option<Celsius> {
        let degrees = if self.is_fahrenheit(code) { (degrees - 32.0) / 1.8 } else { degrees };
        Celsius::try_from(whole(degrees * 10.0, -500, 1000)?).ok()
    }

    /// La teinte, la saturation et la luminosité d'une couleur, de 0 à 1 sauf la teinte.
    fn color(&self, code: &str) -> Option<(f64, f64, f64)> {
        let value = self.value(code)?;
        let (wide, high) = self.most(code);
        if let Some(text) = value.as_str().filter(|text| !text.starts_with('{')) {
            let hex = |from: usize, to: usize| Some(f64::from(u32::from_str_radix(text.get(from..to)?, 16).ok()?));
            return match text.len() {
                12 => Some((hex(0, 4)?, hex(4, 8)? / wide, hex(8, 12)? / high)),
                // Les premières ampoules : rouge, vert, bleu, puis la même couleur en teinte.
                14 => Some((hex(6, 10)?, hex(10, 12)? / 255.0, hex(12, 14)? / 255.0)),
                _ => None,
            };
        }
        let parsed = value.as_str().and_then(|text| serde_json::from_str(text).ok());
        let all: &Value = parsed.as_ref().unwrap_or(value);
        Some((number(&all["h"])?, number(&all["s"])? / wide, number(&all["v"])? / high))
    }

    /// Les bornes d'une couleur. Un produit récent compte jusqu'à mille.
    fn most(&self, code: &str) -> (f64, f64) {
        if let Some(Kind::Color { most: Some((wide, high)), .. }) = self.product.kind(code) {
            return (*wide as f64, *high as f64);
        }
        let fine = |code: &str| matches!(self.product.kind(code), Some(Kind::Number { max, .. }) if *max > 255);
        let recent = code.ends_with("_v2") || self.category == "dd" || fine("bright_value_v2") || fine("bright_value");
        if recent { (1000.0, 1000.0) } else { (255.0, 255.0) }
    }

    fn painted(&self, code: &str, (hue, saturation, level): (f64, f64, f64)) -> Option<Value> {
        let (wide, high) = self.most(code);
        let [hue, saturation, level] =
            [whole(hue, 0, 360)?, whole(saturation * wide, 0, 65_535)?, whole(level * high, 0, 65_535)?];
        let json = matches!(self.product.kind(code), Some(Kind::Color { json: true, .. }));
        Some(if json {
            json!({"h": hue, "s": saturation, "v": level}).to_string().into()
        } else {
            format!("{hue:04x}{saturation:04x}{level:04x}").into()
        })
    }

    /// 0 est ouvert pour Tuya, et fermé pour la maison, sauf si une commande de volet
    /// a été montée à l'envers.
    fn turned(&self, ratio: f64) -> f64 {
        let back = self.category == "clkg" && self.says("control_back_mode", "back");
        if back { ratio } else { 1.0 - ratio }
    }
}

impl Lamp {
    fn is_colored(&self, view: View) -> bool {
        self.color.is_some() && self.mode.as_ref().is_some_and(|mode| view.says(mode, "colour"))
    }

    fn states(&self, view: View) -> Vec<State> {
        let color = self.color.as_ref().and_then(|code| view.color(code));
        let colored = self.is_colored(view);
        let level = match color {
            Some((.., level)) if colored => Some(level),
            _ => self.bright.as_ref().and_then(|code| view.ratio(code)),
        };
        let mode = self.mode.as_ref().and_then(|mode| view.value(mode));
        let color = match (color, mode) {
            (_, Some(mode)) if mode == "white" => self.color.as_ref().map(|_| Color::WHITE),
            (Some((hue, saturation, _)), _) => whole(hue, 0, 360)
                .and_then(|hue| Hue::try_from(hue % 360).ok())
                .zip(percent(saturation))
                .map(|(hue, saturation)| Color { hue, saturation }),
            _ => None,
        };
        // Le plus petit nombre est le blanc le plus chaud.
        let white = self.white.as_ref().and_then(|code| view.ratio(code));
        let white = white.and_then(|ratio| whole(500.0 - ratio * 347.0, 153, 500));
        let all = [
            view.is_on(&self.switch).map(State::Power),
            level.and_then(percent).map(State::Brightness).filter(|_| self.bright.is_some()),
            white.and_then(|white| Mired::try_from(white).ok()).map(State::ColorTemperature),
            color.map(State::Color),
        ];
        all.into_iter().flatten().collect()
    }

    fn write(&self, view: View, command: Command) -> Option<Changes> {
        let mode = |name: &str| self.mode.as_ref().map(|code| (code.clone(), json!(name)));
        let changes = match command {
            Command::SetPower(on) => vec![(self.switch.clone(), json!(on))],
            Command::SetBrightness(level) => {
                let ratio = f64::from(level.get()) / 100.0;
                // Une lampe éteinte garderait sa nouvelle luminosité pour plus tard.
                let lights = level > Percent::MIN && view.is_on(&self.switch) != Some(true);
                let change = match &self.color {
                    Some(code) if self.is_colored(view) => {
                        let (hue, saturation, _) = view.color(code)?;
                        (code.clone(), view.painted(code, (hue, saturation, ratio))?)
                    }
                    _ => self.bright.as_ref().and_then(|code| Some((code.clone(), view.at_ratio(code, ratio)?)))?,
                };
                lights.then(|| (self.switch.clone(), json!(true))).into_iter().chain([change]).collect()
            }
            Command::SetColorTemperature(mired) => {
                let code = self.white.as_ref()?;
                let ratio = (500.0 - f64::from(mired.get())) / 347.0;
                mode("white").into_iter().chain([(code.clone(), view.at_ratio(code, ratio)?)]).collect()
            }
            Command::SetColor(color) => {
                let code = self.color.as_ref()?;
                let level = if self.is_colored(view) {
                    view.color(code).map(|(.., level)| level)
                } else {
                    self.bright.as_ref().and_then(|code| view.ratio(code))
                };
                let (hue, saturation) = (f64::from(color.hue.get()), f64::from(color.saturation.get()) / 100.0);
                let painted = view.painted(code, (hue, saturation, level.unwrap_or(1.0)))?;
                mode("colour").into_iter().chain([(code.clone(), painted)]).collect()
            }
            _ => return None,
        };
        Some(changes)
    }
}

impl Feature {
    fn capabilities(&self) -> Vec<Capability> {
        use Capability as C;
        match self {
            Self::Power(_) => vec![C::Power],
            Self::Lamp(Lamp { bright, white, color, .. }) => {
                let more = [
                    bright.as_ref().map(|_| C::Brightness),
                    white.as_ref().map(|_| C::ColorTemperature),
                    color.as_ref().map(|_| C::Color),
                ];
                [Some(C::Power)].into_iter().chain(more).flatten().collect()
            }
            Self::Cover { .. } => vec![C::CoverPosition],
            Self::Target(_) => vec![C::TargetTemperature],
            Self::Heater { .. } => vec![C::HeatingMode],
            Self::Heating(_) => vec![C::Heating],
            Self::Temperature(_) => vec![C::Temperature],
            Self::Humidity(_) => vec![C::Humidity],
            Self::Illuminance(_) => vec![C::Illuminance],
            Self::Consumption(_) => vec![C::Consumption],
            Self::Battery(_) => vec![C::Battery],
            Self::Flag(capability, ..) => vec![*capability],
        }
    }

    fn states(&self, view: View) -> Vec<State> {
        let one = match self {
            Self::Lamp(lamp) => return lamp.states(view),
            Self::Power(code) => view.is_on(code).map(State::Power),
            Self::Cover { control, set, seen } => {
                let place = [seen, set].into_iter().flatten().find_map(|code| view.ratio(code));
                let moved = || {
                    let told = ["situation_set"].into_iter().chain(control.as_deref());
                    told.filter_map(|code| view.value(code)?.as_str()).find_map(|word| match word {
                        "open" | "fully_open" | "FZ" => Some(Percent::MAX),
                        "close" | "fully_close" | "ZZ" => Some(Percent::MIN),
                        _ => None,
                    })
                };
                place.and_then(|ratio| percent(view.turned(ratio))).or_else(moved).map(State::CoverPosition)
            }
            Self::Target(code) => {
                view.scaled(code).and_then(|degrees| view.celsius(code, degrees)).map(State::TargetTemperature)
            }
            Self::Heater { switch, mode, auto, .. } => {
                let on = switch.as_ref().and_then(|code| view.is_on(code));
                let now = mode.as_ref().and_then(|code| view.value(code)?.as_str());
                let mode = match (on, now) {
                    (Some(false), _) | (_, Some("off")) => Some(HeatingMode::Off),
                    // Un appareil qui climatise n'a pas de mode de chauffage.
                    (_, Some("cold" | "cool" | "freeze" | "wind" | "wet")) => None,
                    (_, Some(now)) if auto.as_deref() == Some(now) => Some(HeatingMode::Auto),
                    (_, Some(_)) | (Some(true), None) => Some(HeatingMode::Heat),
                    (None, None) => None,
                };
                mode.map(State::HeatingMode)
            }
            Self::Heating(code) => view.value(code).map(|value| {
                State::Heating(["heating", "hot", "warming", "heat", "open", "opened"].contains(&word(value).as_str()))
            }),
            Self::Temperature(code) => {
                view.scaled(code).and_then(|degrees| view.celsius(code, degrees)).map(State::Temperature)
            }
            Self::Humidity(code) => view.scaled(code).and_then(|part| percent(part / 100.0)).map(State::Humidity),
            Self::Illuminance(code) => view
                .scaled(code)
                .and_then(|lux| whole(lux, 0, Lux::MAX.get().into()))
                .and_then(|lux| Lux::try_from(lux).ok())
                .map(State::Illuminance),
            Self::Consumption(code) => {
                let kilo = matches!(view.product.kind(code), Some(Kind::Number { unit, .. }) if unit.eq_ignore_ascii_case("kw"));
                let watts = view.scaled(code).map(|power| if kilo { power * 1000.0 } else { power });
                let watts = watts.and_then(|watts| whole(watts, 0, Watts::MAX.get().into()));
                watts.and_then(|watts| Watts::try_from(watts).ok()).map(State::Consumption)
            }
            Self::Battery(code) if code == "battery_state" => {
                let level = view.value(code).and_then(|value| match word(value).as_str() {
                    "low" => Some(0.1),
                    "middle" => Some(0.5),
                    "high" => Some(1.0),
                    _ => None,
                });
                level.and_then(percent).map(State::Battery)
            }
            Self::Battery(code) => view.scaled(code).and_then(|part| percent(part / 100.0)).map(State::Battery),
            Self::Flag(capability, code, words) => view.value(code).and_then(|value| {
                let seen = value.as_bool().unwrap_or_else(|| words.contains(&word(value).as_str()));
                Some(match capability {
                    Capability::Contact => State::Contact(seen),
                    Capability::Occupancy => State::Occupancy(seen),
                    Capability::Smoke => State::Smoke(seen),
                    Capability::CarbonMonoxide => State::CarbonMonoxide(seen),
                    Capability::WaterLeak => State::WaterLeak(seen),
                    _ => return None,
                })
            }),
        };
        one.into_iter().collect()
    }

    /// Ce que la commande change, ou `None` si ce n'est pas pour elle.
    fn write(&self, view: View, command: Command) -> Option<Result<Changes, &'static str>> {
        const ODD: &str = "l'appareil ne donne pas de quoi écrire cette valeur";
        let changes = match (self, command) {
            (Self::Lamp(lamp), _) if self.capabilities().contains(&command.target_state().capability()) => {
                lamp.write(view, command).ok_or(ODD)
            }
            (Self::Power(code), Command::SetPower(on)) => Ok(vec![(code.clone(), json!(on))]),
            (Self::Cover { set: Some(code), .. }, Command::SetCoverPosition(open)) => {
                let raw = view.at_ratio(code, view.turned(f64::from(open.get()) / 100.0));
                raw.map(|raw| vec![(code.clone(), raw)]).ok_or(ODD)
            }
            (Self::Cover { control: Some(code), .. }, Command::SetCoverPosition(open)) => {
                let special = code == "mach_operate";
                match open {
                    Percent::MAX => Ok(vec![(code.clone(), json!(if special { "FZ" } else { "open" }))]),
                    Percent::MIN => Ok(vec![(code.clone(), json!(if special { "ZZ" } else { "close" }))]),
                    _ => Err("ce volet s'ouvre ou se ferme en entier"),
                }
            }
            (Self::Target(code), Command::SetTargetTemperature(target)) => {
                let Some(Kind::Number { scale, .. }) = view.product.kind(code) else { return Some(Err(ODD)) };
                let degrees = f64::from(target.get()) / 10.0;
                let degrees = if view.is_fahrenheit(code) { degrees * 1.8 + 32.0 } else { degrees };
                let raw = degrees * 10_f64.powi(i32::try_from(*scale).unwrap_or_default());
                view.notch(code, raw).map(|raw| vec![(code.clone(), raw)]).ok_or(ODD)
            }
            (Self::Heater { switch, mode, heat, auto }, Command::SetHeatingMode(wanted)) => {
                let on = switch.as_ref().map(|code| (code.clone(), json!(wanted != HeatingMode::Off)));
                let chosen = match wanted {
                    HeatingMode::Off if switch.is_some() => None,
                    HeatingMode::Off => Some("off"),
                    HeatingMode::Auto => auto.as_deref(),
                    HeatingMode::Heat => heat.as_deref(),
                };
                let chosen = mode.as_ref().zip(chosen).map(|(code, chosen)| (code.clone(), json!(chosen)));
                Ok(on.into_iter().chain(chosen).collect())
            }
            _ => return None,
        };
        Some(changes)
    }
}

impl Part {
    /// L'identifiant de l'appareil Tuya, puis ce qui distingue cette partie.
    pub(crate) fn id(&self, device: &str) -> Option<DeviceId> {
        let id = if self.suffix.is_empty() { device.to_owned() } else { format!("{device}-{}", self.suffix) };
        DeviceId::new(id).ok()
    }

    /// L'appareil que la maison reçoit.
    pub(crate) fn offered(&self, device: &str, name: &str, view: View) -> Option<Device> {
        let name = if self.label.is_empty() { name.to_owned() } else { format!("{name} {}", self.label) };
        Some(Device {
            id: self.id(device)?,
            name,
            placement: None,
            capabilities: self.features.iter().flat_map(Feature::capabilities).collect(),
            thermostat: self.thermostat(view),
            actions: BTreeSet::new(),
        })
    }

    fn thermostat(&self, view: View) -> Option<Thermostat> {
        let target =
            self.features.iter().find_map(|one| if let Feature::Target(code) = one { Some(code) } else { None });
        let modes = self.features.iter().find_map(|one| match one {
            Feature::Heater { switch, auto, .. } => {
                let off = (switch.is_some() || view.choices("mode").iter().any(|mode| mode == "off"))
                    .then_some(HeatingMode::Off);
                let auto = auto.as_ref().map(|_| HeatingMode::Auto);
                Some([off, auto, Some(HeatingMode::Heat)].into_iter().flatten().collect())
            }
            _ => None,
        });
        if target.is_none() && modes.is_none() {
            return None;
        }
        let limits = target.and_then(|code| {
            let Some(Kind::Number { min, max, scale, step, .. }) = view.product.kind(code) else { return None };
            let unit = 10_f64.powi(i32::try_from(*scale).ok()?);
            let step = if view.is_fahrenheit(code) { 5 } else { whole(*step as f64 / unit * 10.0, 1, 100)? };
            let bound = |raw: i64| view.celsius(code, raw as f64 / unit);
            Some((bound(*min)?, bound(*max)?, NonZeroU16::new(u16::try_from(step).ok()?)?))
        });
        let (min, max, step) =
            limits.or(Some((Celsius::new(50).ok()?, Celsius::new(300).ok()?, NonZeroU16::new(5)?)))?;
        Thermostat::new(min, max, step, modes.unwrap_or_default()).ok()
    }

    /// Ce que la maison voit en ce moment.
    pub(crate) fn states(&self, view: View) -> Vec<State> {
        self.features.iter().flat_map(|feature| feature.states(view)).collect()
    }

    /// Ce qu'il faut écrire pour suivre une commande, et la valeur que l'appareil
    /// annoncera : il range la plupart dans ses propres crans.
    pub(crate) fn write(&self, view: View, command: Command) -> Result<(Changes, State), &'static str> {
        let changes = self.features.iter().find_map(|feature| feature.write(view, command));
        let changes = changes.unwrap_or(Err("cet appareil ne sait pas faire cela"))?;
        let wanted = command.target_state();
        // Un volet met du temps à y arriver, et le dit en chemin.
        if matches!(wanted, State::CoverPosition(_)) {
            return Ok((changes, wanted));
        }
        let mut values = view.values.clone();
        values.extend(changes.iter().cloned());
        let after = self.states(View { values: &values, ..view });
        let expected = after.into_iter().find(|state| state.capability() == wanted.capability());
        Ok((changes, expected.unwrap_or(wanted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un produit, écrit comme le service le décrit. Un « ! » marque ce qui se commande.
    fn product(specs: Value) -> Product {
        let list = |written: bool| {
            let all = specs.as_object().unwrap().iter().filter(|(code, _)| !written || code.ends_with('!'));
            let all = all.map(|(code, spec)| {
                json!({"code": code.trim_end_matches('!'), "type": spec[0], "values": spec[1].to_string()})
            });
            all.collect::<Vec<_>>()
        };
        let mut product = Product::default();
        product.specify(&json!({"status": list(false), "functions": list(true)}));
        product
    }

    fn values(all: Value) -> Values {
        all.as_object().unwrap().clone().into_iter().collect()
    }

    fn range(min: i64, max: i64, scale: u32, unit: &str) -> Value {
        json!(["Integer", {"min": min, "max": max, "scale": scale, "step": 1, "unit": unit}])
    }

    fn switch() -> Value {
        json!(["Boolean", {}])
    }

    /// Le nom, les capacités et les valeurs de chaque appareil de la maison.
    fn seen(category: &str, specs: Value, now: Value) -> Vec<(String, Vec<Capability>, Vec<State>)> {
        let (product, values) = (product(specs), values(now));
        let view = View { category, product: &product, values: &values };
        let show = |part: Part| {
            let device = part.offered("a1", "Salon", view).unwrap();
            (device.name, device.capabilities.into_iter().collect(), part.states(view))
        };
        view.parts().into_iter().map(show).collect()
    }

    fn write(category: &str, specs: Value, now: Value, command: Command) -> Result<(Value, State), &'static str> {
        let (product, values) = (product(specs), values(now));
        let view = View { category, product: &product, values: &values };
        let (changes, expected) = view.parts()[0].write(view, command)?;
        Ok((Value::Object(changes.into_iter().collect()), expected))
    }

    fn part(value: u8) -> Percent {
        Percent::new(value).unwrap()
    }

    fn bulb() -> Value {
        json!({
            "switch_led!": switch(), "work_mode!": ["Enum", {"range": ["white", "colour", "scene"]}],
            "bright_value_v2!": range(10, 1000, 0, ""), "temp_value_v2!": range(0, 1000, 0, ""),
            "colour_data_v2!": ["Json", {"h": {"min": 0, "max": 360}, "s": {"min": 0, "max": 1000},
                "v": {"min": 0, "max": 1000}}],
        })
    }

    #[test]
    fn a_power_strip_gives_one_device_per_socket() {
        use Capability as C;
        let specs = json!({"switch_1!": switch(), "switch_2!": switch(), "switch_usb1!": switch(),
            "cur_power": range(0, 50_000, 1, "W")});
        let all = seen("cz", specs, json!({"switch_1": true, "switch_2": false, "cur_power": 124}));
        let watts = State::Consumption(Watts::new(12).unwrap());
        assert_eq!(
            all,
            [
                ("Salon".into(), vec![C::Power, C::Consumption], vec![State::Power(true), watts]),
                ("Salon 2".into(), vec![C::Power], vec![State::Power(false)]),
                ("Salon USB 1".into(), vec![C::Power], vec![]),
            ]
        );
    }

    #[test]
    fn a_bulb_follows_its_mode() {
        let color = r#"{"h":240,"s":1000,"v":300}"#;
        let now = |mode: &str| {
            json!({"switch_led": true, "work_mode": mode, "bright_value_v2": 505, "temp_value_v2": 0,
                "colour_data_v2": color})
        };
        let white = seen("dj", bulb(), now("white"));
        let warm = State::ColorTemperature(Mired::new(500).unwrap());
        let states = [State::Power(true), State::Brightness(part(50)), warm, State::Color(Color::WHITE)];
        assert_eq!(white[0].2, states);
        let blue = Color { hue: Hue::new(240).unwrap(), saturation: part(100) };
        let colored = seen("dj", bulb(), now("colour"));
        assert_eq!(colored[0].2[1], State::Brightness(part(30)));
        assert_eq!(colored[0].2[3], State::Color(blue));

        let dim = Command::SetBrightness(part(50));
        let (sent, expected) = write("dj", bulb(), now("white"), dim).unwrap();
        assert_eq!((sent, expected), (json!({"bright_value_v2": 505}), dim.target_state()));
        let (sent, _) = write("dj", bulb(), now("colour"), dim).unwrap();
        assert_eq!(sent, json!({"colour_data_v2": r#"{"h":240,"s":1000,"v":500}"#}));
        let (sent, expected) = write("dj", bulb(), now("white"), Command::SetColor(blue)).unwrap();
        assert_eq!(sent["work_mode"], "colour");
        assert_eq!((&sent["colour_data_v2"], expected), (&r#"{"h":240,"s":1000,"v":500}"#.into(), State::Color(blue)));
        let cold = Command::SetColorTemperature(Mired::new(153).unwrap());
        let (sent, expected) = write("dj", bulb(), now("colour"), cold).unwrap();
        assert_eq!(sent, json!({"work_mode": "white", "temp_value_v2": 1000}));
        assert_eq!(expected, cold.target_state());
        // Éteinte, elle s'allume avec sa luminosité.
        let off = json!({"switch_led": false, "work_mode": "white", "bright_value_v2": 10});
        assert_eq!(write("dj", bulb(), off, dim).unwrap().0["switch_led"], true);
    }

    #[test]
    fn older_bulbs_write_their_colour_in_hexadecimal() {
        let mut specs = bulb();
        specs["colour_data_v2!"] = json!(["String", {}]);
        let now = json!({"work_mode": "colour", "colour_data_v2": "007803e801f4"});
        let green = Color { hue: Hue::new(120).unwrap(), saturation: part(100) };
        let all = seen("dj", specs.clone(), now.clone());
        assert_eq!(all[0].2, [State::Brightness(part(50)), State::Color(green)]);
        let (sent, _) = write("dj", specs, now, Command::SetColor(green)).unwrap();
        assert_eq!(sent["colour_data_v2"], "007803e801f4");
        let first = json!({"switch_led!": switch(), "colour_data!": ["String", {}]});
        let all = seen("dj", first, json!({"colour_data": "00ff000078ffff"}));
        assert_eq!(all[0].2, [State::Color(green)]);
    }

    #[test]
    fn a_curtain_counts_the_other_way() {
        let specs = json!({"control!": ["Enum", {"range": ["open", "stop", "close"]}],
            "percent_control!": range(0, 100, 0, "%"), "percent_state": range(0, 100, 0, "%")});
        let now = json!({"control": "open", "percent_control": 20, "percent_state": 90});
        assert_eq!(seen("cl", specs.clone(), now.clone())[0].2, [State::CoverPosition(part(10))]);
        let open = Command::SetCoverPosition(part(80));
        assert_eq!(write("cl", specs, now, open).unwrap(), (json!({"percent_control": 20}), open.target_state()));

        let simple = json!({"control!": ["Enum", {"range": ["open", "stop", "close"]}]});
        assert_eq!(
            write("cl", simple.clone(), json!({}), Command::SetCoverPosition(Percent::MIN)).unwrap().0,
            json!({"control": "close"})
        );
        assert!(write("cl", simple.clone(), json!({}), open).is_err());
        assert_eq!(seen("cl", simple, json!({"control": "stop"}))[0].2, []);

        let wall =
            json!({"percent_control!": range(0, 100, 0, "%"), "control!": ["Enum", {"range": ["open", "close"]}]});
        let back = json!({"percent_control": 20, "control_back_mode": "back"});
        assert_eq!(seen("clkg", wall, back)[0].2, [State::CoverPosition(part(20))]);
    }

    #[test]
    fn a_thermostat_heats_in_its_own_unit() {
        let specs = json!({"switch!": switch(), "mode!": ["Enum", {"range": ["auto", "manual"]}],
            "temp_set!": ["Integer", {"min": 50, "max": 350, "scale": 1, "step": 5, "unit": "℃"}],
            "temp_current": range(0, 500, 1, "℃"), "work_state": ["Enum", {"range": ["heating", "stop"]}]});
        let now =
            json!({"switch": true, "mode": "auto", "temp_set": 210, "temp_current": 194, "work_state": "heating"});
        let degrees = |tenths| Celsius::new(tenths).unwrap();
        assert_eq!(
            seen("wk", specs.clone(), now.clone())[0].2,
            [
                State::TargetTemperature(degrees(210)),
                State::HeatingMode(HeatingMode::Auto),
                State::Heating(true),
                State::Temperature(degrees(194)),
            ]
        );
        let (known, all) = (product(specs.clone()), values(now.clone()));
        let view = View { category: "wk", product: &known, values: &all };
        let device = view.parts()[0].offered("a1", "Salon", view).unwrap();
        let thermostat = device.thermostat.unwrap();
        assert_eq!((thermostat.range(), thermostat.step().get()), ((degrees(50), degrees(350)), 5));
        assert_eq!(thermostat.modes().len(), 3);

        // Une consigne entre deux crans va au plus proche, et la maison le sait.
        let wanted = Command::SetTargetTemperature(degrees(223));
        let expected = State::TargetTemperature(degrees(225));
        assert_eq!(write("wk", specs.clone(), now.clone(), wanted).unwrap(), (json!({"temp_set": 225}), expected));
        let heat = Command::SetHeatingMode(HeatingMode::Heat);
        let (sent, expected) = write("wk", specs, now, heat).unwrap();
        assert_eq!((sent, expected), (json!({"switch": true, "mode": "manual"}), heat.target_state()));

        let american = json!({"switch!": switch(), "temp_set!": range(41, 95, 0, "℉")});
        let (sent, expected) = write("wk", american, json!({}), Command::SetTargetTemperature(degrees(200))).unwrap();
        assert_eq!((sent, expected), (json!({"temp_set": 68}), State::TargetTemperature(degrees(200))));
    }

    #[test]
    fn a_sensor_says_what_it_sees() {
        let battery = State::Battery(part(80));
        let smoke = json!({"smoke_sensor_status": ["Enum", {"range": ["alarm", "normal"]}],
            "battery_percentage": range(0, 100, 0, "%")});
        let all = seen("ywbj", smoke, json!({"smoke_sensor_status": "alarm", "battery_percentage": 80}));
        assert_eq!(all[0].2, [battery, State::Smoke(true)]);
        let door = json!({"doorcontact_state": switch(), "battery_state": ["Enum", {"range": ["low", "high"]}]});
        let all = seen("mcs", door, json!({"doorcontact_state": false, "battery_state": "low"}));
        assert_eq!(all[0].2, [State::Battery(part(10)), State::Contact(false)]);
        let weather = json!({"va_temperature": range(-200, 600, 1, "℃"), "va_humidity": range(0, 100, 0, "%"),
            "bright_value": range(0, 1000, 0, "lux")});
        let all = seen("wsdcg", weather, json!({"va_temperature": -52, "va_humidity": 61, "bright_value": 300}));
        let lux = State::Illuminance(Lux::new(300).unwrap());
        let cold = State::Temperature(Celsius::new(-52).unwrap());
        assert_eq!(all[0].2, [cold, State::Humidity(part(61)), lux]);
    }

    #[test]
    fn what_opens_the_house_is_never_a_switch() {
        for category in ["ms", "ckmkzq", "bxx"] {
            assert!(seen(category, json!({"switch_1!": switch()}), json!({})).is_empty(), "{category}");
        }
        let garage = json!({"switch_1!": switch(), "doorcontact_state": switch()});
        assert_eq!(seen("ckmkzq", garage, json!({}))[0].1, [Capability::Contact]);
    }

    #[test]
    fn a_fan_keeps_its_light_apart() {
        let specs = json!({"switch!": switch(), "light!": switch(), "bright_value!": range(10, 1000, 0, "")});
        let all = seen("fs", specs, json!({"switch": true, "light": false}));
        assert_eq!((all[0].0.as_str(), all[0].1.as_slice()), ("Salon", &[Capability::Power][..]));
        assert_eq!((all[1].0.as_str(), all[1].1.len()), ("Salon lumière", 2));
    }
}
