//! Traduit les appareils décrits par Zigbee2MQTT vers le modèle.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use genkano_link::{Health, Node, Progress};
use genkano_model::{
    Capability, Celsius, Color, Command, Device, DeviceId, HeatingMode, Hue, Lux, Mired, Percent, State, Thermostat,
    Watts,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Droits d'une propriété, en bits.
const PUBLISHED: u8 = 0b001;
const SETTABLE: u8 = 0b010;
const READABLE: u8 = 0b100;

/// La propriété des boutons. Elle annonce un geste, pas un état.
pub(crate) const ACTION: &str = "action";

/// Ce que l'hôte accepte pour un appareil. Une télécommande en annonce parfois
/// 800, et l'hôte refuserait alors la liste entière, avec tous les appareils.
const MAX_ACTIONS: usize = 200;

/// Le choix qui annonce de la fumée, quand ce n'est pas un oui ou non.
const SMOKE_ALARM: &str = "alarm";

/// Un appareil de `bridge/devices`.
#[derive(Deserialize)]
pub(crate) struct Announced {
    pub ieee_address: String,
    pub friendly_name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    disabled: bool,
    #[serde(default = "yes")]
    supported: bool,
    #[serde(default)]
    interview_state: Interview,
    definition: Option<Definition>,
}

fn yes() -> bool {
    true
}

/// Absent des anciennes versions, qui ne listaient que les appareils reconnus.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Interview {
    Pending,
    InProgress,
    Failed,
    #[default]
    #[serde(other)]
    Successful,
}

#[derive(Deserialize)]
struct Definition {
    #[serde(default)]
    vendor: String,
    #[serde(default)]
    model: String,
    exposes: Vec<Expose>,
}

/// Une propriété, ou un groupe de propriétés comme `light`.
#[derive(Deserialize)]
struct Expose {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    property: String,
    #[serde(default)]
    access: u8,
    endpoint: Option<String>,
    #[serde(default)]
    features: Vec<Expose>,
    /// Les choix d'une énumération.
    #[serde(default)]
    values: Vec<Value>,
    value_on: Option<Value>,
    value_off: Option<Value>,
    value_min: Option<f64>,
    value_max: Option<f64>,
    value_step: Option<f64>,
}

/// Un appareil du modèle et les propriétés Zigbee2MQTT de ses capacités.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unit {
    pub device: Device,
    pub channels: BTreeMap<Capability, Channel>,
}

/// La propriété Zigbee2MQTT d'une capacité.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Channel {
    pub property: String,
    pub readable: bool,
    format: Format,
}

#[derive(Debug, Clone, PartialEq)]
enum Format {
    Binary { on: Value, off: Value },
    Number { min: f64, max: f64, step: f64 },
    Choice(Vec<String>),
    Color,
}

impl Announced {
    /// L'appareil physique à montrer, sauf le coordinateur et un appareil désactivé.
    pub fn node(&self, units: &[Unit]) -> Option<Node> {
        if self.kind == "Coordinator" || self.disabled {
            return None;
        }
        let product = self.definition.as_ref().map(|known| format!("{} {}", known.vendor, known.model));
        Some(Node {
            address: self.ieee_address.clone(),
            name: self.friendly_name.clone(),
            product: product.map(|product| product.trim().to_owned()).filter(|product| !product.is_empty()),
            progress: match self.interview_state {
                Interview::Pending | Interview::InProgress => Progress::Joining,
                Interview::Failed => Progress::Failed,
                Interview::Successful if self.supported => Progress::Ready,
                Interview::Successful => Progress::Unsupported,
            },
            devices: units.iter().map(|unit| unit.device.id.clone()).collect(),
            health: Health::default(),
            calls: Vec::new(),
        })
    }

    /// Les appareils du modèle. Un interrupteur à deux touches en donne deux.
    ///
    /// La liste est vide pour le coordinateur, un appareil désactivé ou un
    /// appareil que Zigbee2MQTT n'a pas encore reconnu.
    pub fn units(&self) -> Vec<Unit> {
        let Some(definition) = &self.definition else { return Vec::new() };
        if self.kind == "Coordinator" || self.disabled {
            return Vec::new();
        }
        let mut parts: BTreeMap<Option<&str>, BTreeMap<Capability, Channel>> = BTreeMap::new();
        for expose in &definition.exposes {
            let endpoint = expose.endpoint.as_deref();
            let nested = expose.features.iter().map(|feature| (expose.kind.as_str(), feature));
            for (group, property) in nested.chain([("", expose)]) {
                if let Some((capability, channel)) = channel(group, property) {
                    let endpoint = property.endpoint.as_deref().or(endpoint);
                    parts.entry(endpoint).or_default().entry(capability).or_insert(channel);
                }
            }
        }
        if parts.is_empty() {
            parts.insert(None, BTreeMap::new());
        }
        let mut units: Vec<_> =
            parts.into_iter().filter_map(|(endpoint, channels)| self.unit(endpoint, channels)).collect();
        // Les boutons appartiennent à tout l'appareil : le premier les porte.
        if let Some(unit) = units.first_mut() {
            unit.device.actions = actions(&definition.exposes);
        }
        units
    }

    fn unit(&self, endpoint: Option<&str>, channels: BTreeMap<Capability, Channel>) -> Option<Unit> {
        let (id, name) = match endpoint {
            None => (self.ieee_address.clone(), self.friendly_name.clone()),
            Some(endpoint) => {
                (format!("{}/{endpoint}", self.ieee_address), format!("{} {endpoint}", self.friendly_name))
            }
        };
        let device = Device {
            id: DeviceId::new(id).ok()?,
            name,
            placement: None,
            capabilities: channels.keys().copied().collect(),
            thermostat: thermostat(&channels),
            actions: BTreeSet::new(),
        };
        Some(Unit { device, channels })
    }
}

/// Ce que les boutons d'un appareil annoncent dans [`ACTION`].
fn actions(exposes: &[Expose]) -> BTreeSet<String> {
    let action = exposes.iter().filter(|expose| expose.property == ACTION && expose.access & PUBLISHED != 0);
    action.flat_map(|expose| names(&expose.values)).take(MAX_ACTIONS).collect()
}

fn names(values: &[Value]) -> impl Iterator<Item = String> {
    values.iter().filter_map(Value::as_str).map(str::to_owned)
}

/// Les limites du chauffage. Une limite absente ou impossible prend une valeur courante.
fn thermostat(channels: &BTreeMap<Capability, Channel>) -> Option<Thermostat> {
    let Format::Number { min, max, step } = channels.get(&Capability::TargetTemperature)?.format else { return None };
    let tenths = |degrees: f64, usual| Celsius::try_from(rounded(degrees * 10.0)).or(Celsius::new(usual)).ok();
    let step = u16::try_from(rounded(step * 10.0)).ok().and_then(NonZeroU16::new).or(NonZeroU16::new(5))?;
    let modes = match channels.get(&Capability::HeatingMode).map(|channel| &channel.format) {
        Some(Format::Choice(values)) => values.iter().filter_map(|value| heating_mode(value)).collect(),
        _ => BTreeSet::new(),
    };
    Thermostat::new(tenths(min, 50)?, tenths(max, 350)?, step, modes).ok()
}

fn heating_mode(name: &str) -> Option<HeatingMode> {
    match name {
        "off" => Some(HeatingMode::Off),
        "auto" => Some(HeatingMode::Auto),
        "heat" => Some(HeatingMode::Heat),
        _ => None,
    }
}

fn heating_mode_name(mode: HeatingMode) -> &'static str {
    match mode {
        HeatingMode::Off => "off",
        HeatingMode::Auto => "auto",
        HeatingMode::Heat => "heat",
    }
}

/// La capacité d'une propriété, si le modèle la connaît.
fn channel(group: &str, expose: &Expose) -> Option<(Capability, Channel)> {
    let capability = match (group, expose.name.as_str()) {
        ("light" | "switch", "state") => Capability::Power,
        ("light", "brightness") => Capability::Brightness,
        ("light", "color_temp") => Capability::ColorTemperature,
        // Zigbee2MQTT convertit lui-même la teinte pour une lampe qui compte autrement.
        ("light", "color_hs" | "color_xy") => Capability::Color,
        ("cover", "position") => Capability::CoverPosition,
        ("lock", "state") => Capability::Lock,
        ("lock", "lock_state") => Capability::LockJammed,
        ("climate", "system_mode") => Capability::HeatingMode,
        ("climate", "running_state") => Capability::Heating,
        ("climate", "occupied_heating_setpoint" | "current_heating_setpoint") => Capability::TargetTemperature,
        ("climate", "local_temperature") | ("", "temperature") => Capability::Temperature,
        ("", "humidity") => Capability::Humidity,
        ("", "occupancy" | "presence") => Capability::Occupancy,
        ("", "contact") => Capability::Contact,
        // Quelques détecteurs disent `alarm` ou `normal` au lieu d'un oui ou non.
        ("", "smoke" | "smoke_state" | "smoke_sensor_state" | "smoke_alarm_1") => Capability::Smoke,
        ("", "carbon_monoxide") => Capability::CarbonMonoxide,
        ("", "water_leak") => Capability::WaterLeak,
        ("", "illuminance") => Capability::Illuminance,
        ("", "power") => Capability::Consumption,
        ("", "battery") => Capability::Battery,
        _ => return None,
    };
    let needed = if is_command(capability) { PUBLISHED | SETTABLE } else { PUBLISHED };
    if expose.access & needed != needed || expose.property.is_empty() {
        return None;
    }
    let format = match expose.kind.as_str() {
        "binary" => Format::Binary { on: expose.value_on.clone()?, off: expose.value_off.clone()? },
        "numeric" => {
            let min = expose.value_min.unwrap_or(f64::MIN);
            let max = expose.value_max.unwrap_or(f64::MAX);
            if min >= max || (capability == Capability::Brightness && expose.value_max.is_none_or(|max| max <= 0.0)) {
                return None;
            }
            Format::Number { min, max, step: expose.value_step.unwrap_or(0.0) }
        }
        "enum" => {
            let values: Vec<_> = names(&expose.values).collect();
            // Un seul mode ne laisse aucun choix.
            let modes = values.iter().filter(|value| heating_mode(value).is_some()).count();
            if capability == Capability::HeatingMode && modes < 2 {
                return None;
            }
            if capability == Capability::Smoke && !values.iter().any(|value| value == SMOKE_ALARM) {
                return None;
            }
            Format::Choice(values)
        }
        "composite" if capability == Capability::Color => Format::Color,
        _ => return None,
    };
    let readable = expose.access & READABLE != 0;
    Some((capability, Channel { property: expose.property.clone(), readable, format }))
}

fn is_command(capability: Capability) -> bool {
    match capability {
        Capability::Power
        | Capability::Brightness
        | Capability::ColorTemperature
        | Capability::Color
        | Capability::CoverPosition
        | Capability::TargetTemperature
        | Capability::HeatingMode
        | Capability::Lock
        | Capability::Playing
        | Capability::Volume
        | Capability::Vacuum => true,
        Capability::Temperature
        | Capability::Humidity
        | Capability::Occupancy
        | Capability::Contact
        | Capability::Heating
        | Capability::LockJammed
        | Capability::Smoke
        | Capability::CarbonMonoxide
        | Capability::WaterLeak
        | Capability::Illuminance
        | Capability::Consumption
        | Capability::Battery => false,
    }
}

impl Channel {
    /// Lit une valeur publiée. Une valeur absente, `null` ou impossible est ignorée.
    pub fn decode(&self, capability: Capability, value: &Value) -> Option<State> {
        let (min, max) = match &self.format {
            Format::Binary { on, off } => {
                let on = if value == on {
                    true
                } else if value == off {
                    false
                } else {
                    return None;
                };
                return match capability {
                    Capability::Power => Some(State::Power(on)),
                    Capability::Lock => Some(State::Lock(on)),
                    Capability::Occupancy => Some(State::Occupancy(on)),
                    Capability::Contact => Some(State::Contact(on)),
                    Capability::Smoke => Some(State::Smoke(on)),
                    Capability::CarbonMonoxide => Some(State::CarbonMonoxide(on)),
                    Capability::WaterLeak => Some(State::WaterLeak(on)),
                    _ => None,
                };
            }
            Format::Color => return color(value).map(State::Color),
            Format::Number { min, max, .. } => (*min, *max),
            Format::Choice(_) => {
                let choice = value.as_str()?;
                return match capability {
                    Capability::HeatingMode => heating_mode(choice).map(State::HeatingMode),
                    Capability::Heating => Some(State::Heating(choice == "heat")),
                    Capability::LockJammed => Some(State::LockJammed(choice == "not_fully_locked")),
                    // « unknown » ou « detecting » ne veut pas dire que tout va bien.
                    Capability::Smoke => match choice {
                        SMOKE_ALARM => Some(State::Smoke(true)),
                        "normal" | "none" => Some(State::Smoke(false)),
                        _ => None,
                    },
                    _ => None,
                };
            }
        };
        let number = value.as_f64()?;
        let percent = || Percent::try_from(rounded(number)).ok();
        let tenths = || Celsius::try_from(rounded(number * 10.0)).ok();
        match capability {
            // Une lampe au plus bas reste visible : 1 %, jamais 0.
            Capability::Brightness if number > 0.0 => {
                Percent::try_from(rounded(number / max * 100.0).clamp(1, 100)).ok().map(State::Brightness)
            }
            Capability::Brightness => Some(State::Brightness(Percent::MIN)),
            Capability::ColorTemperature => {
                let bounds = (i64::from(Mired::MIN.get()), i64::from(Mired::MAX.get()));
                let mired = rounded(number.clamp(min, max)).clamp(bounds.0, bounds.1);
                Mired::try_from(mired).ok().map(State::ColorTemperature)
            }
            Capability::CoverPosition => percent().map(State::CoverPosition),
            Capability::TargetTemperature => tenths().map(State::TargetTemperature),
            Capability::Temperature => tenths().map(State::Temperature),
            Capability::Humidity => percent().map(State::Humidity),
            Capability::Consumption => Watts::try_from(rounded(number)).ok().map(State::Consumption),
            Capability::Battery => percent().map(State::Battery),
            Capability::Illuminance => Lux::try_from(rounded(number)).ok().map(State::Illuminance),
            _ => None,
        }
    }

    /// La valeur à envoyer, ramenée à ce que l'appareil accepte.
    pub fn encode(&self, command: Command) -> Option<Value> {
        let number = match (&self.format, command) {
            (Format::Binary { on, off }, Command::SetPower(value) | Command::SetLock(value)) => {
                return Some(if value { on.clone() } else { off.clone() });
            }
            (Format::Choice(values), Command::SetHeatingMode(mode)) => {
                let name = heating_mode_name(mode);
                return values.iter().any(|value| value == name).then(|| name.into());
            }
            (Format::Color, Command::SetColor(Color { hue, saturation })) => {
                return Some(json!({"hue": hue.get(), "saturation": saturation.get()}));
            }
            (Format::Number { max, .. }, Command::SetBrightness(level)) => {
                return Some(rounded(f64::from(level.get()) / 100.0 * max).into());
            }
            (_, Command::SetColorTemperature(mired)) => f64::from(mired.get()),
            (_, Command::SetCoverPosition(open)) => f64::from(open.get()),
            (_, Command::SetTargetTemperature(target)) => f64::from(target.get()) / 10.0,
            _ => return None,
        };
        let Format::Number { min, max, step } = self.format else { return None };
        let stepped = if step > 0.0 { (number / step).round() * step } else { number };
        // Le pas peut laisser une poussière binaire : 21,400000000000002.
        let value = (stepped.clamp(min, max) * 10.0).round() / 10.0;
        Some(if value.fract() == 0.0 { rounded(value).into() } else { value.into() })
    }
}

/// La couleur publiée. Une lampe qui ne donne que ses coordonnées dans l'espace
/// CIE 1931 est convertie, avec les couleurs primaires de sRGB.
fn color(value: &Value) -> Option<Color> {
    let part = |name: &str| value.get(name)?.as_f64();
    if let (Some(hue), Some(saturation)) = (part("hue"), part("saturation")) {
        let hue = Hue::try_from(rounded(hue).rem_euclid(360)).ok()?;
        return Some(Color { hue, saturation: Percent::try_from(rounded(saturation)).ok()? });
    }
    let (x, y) = (part("x")?, part("y")?);
    if y <= 0.0 {
        return None;
    }
    let (x, z) = (x / y, (1.0 - x - y) / y);
    let linear =
        [3.2406 * x - 1.5372 - 0.4986 * z, -0.9689 * x + 1.8758 + 0.0415 * z, 0.0557 * x - 0.2040 + 1.0570 * z]
            .map(|part| part.max(0.0));
    let most = linear.iter().copied().fold(0.0, f64::max);
    Color::from_rgb(linear.map(|part| {
        let part = part / most;
        if part <= 0.003_130_8 { part * 12.92 } else { 1.055 * part.powf(1.0 / 2.4) - 0.055 }
    }))
}

/// L'entier le plus proche.
fn rounded(number: f64) -> i64 {
    // La conversion sature aux bornes de `i64`, elle ne déborde pas.
    number.round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(name: &str) -> Vec<Unit> {
        let devices: Vec<Announced> = serde_json::from_str(include_str!("../tests/devices.json")).unwrap();
        devices.iter().find(|device| device.friendly_name == name).unwrap().units()
    }

    fn capabilities(name: &str) -> Vec<(String, Vec<Capability>)> {
        let units = units(name).into_iter();
        units.map(|unit| (unit.device.name, unit.device.capabilities.into_iter().collect())).collect()
    }

    #[test]
    fn real_devices_get_their_capabilities() {
        use Capability::*;
        assert_eq!(
            capabilities("salon/plafonnier"),
            [("salon/plafonnier".into(), vec![Power, Brightness, ColorTemperature])]
        );
        assert_eq!(capabilities("volet"), [("volet".into(), vec![CoverPosition, Battery])]);
        assert_eq!(capabilities("porte"), [("porte".into(), vec![Lock, LockJammed, Battery])]);
        assert_eq!(capabilities("fenetre"), [("fenetre".into(), vec![Contact, Battery])]);
        assert_eq!(capabilities("telecommande"), [("telecommande".into(), vec![Battery])]);
        assert_eq!(
            capabilities("chauffage bureau"),
            [("chauffage bureau".into(), vec![TargetTemperature, HeatingMode, Heating, Temperature, Battery])]
        );
        assert!(capabilities("Coordinator").is_empty());
        assert!(capabilities("en cours").is_empty());
    }

    #[test]
    fn each_gang_of_a_switch_is_a_device() {
        let units = units("couloir");
        let ids: Vec<_> = units.iter().map(|unit| unit.device.id.as_str()).collect();
        assert_eq!(ids, ["0x0000000000000002/left", "0x0000000000000002/right"]);
        assert_eq!(units[1].channels[&Capability::Power].property, "state_right");
    }

    #[test]
    fn an_open_window_is_not_in_contact() {
        let units = units("fenetre");
        let channel = &units[0].channels[&Capability::Contact];
        assert_eq!(channel.decode(Capability::Contact, &json!(false)), Some(State::Contact(true)));
        assert_eq!(channel.decode(Capability::Contact, &json!(true)), Some(State::Contact(false)));
        assert_eq!(channel.decode(Capability::Contact, &Value::Null), None);
    }

    #[test]
    fn colors_are_read_both_ways() {
        let exposes = json!([{"type": "light", "features": [
            {"type": "binary", "name": "state", "property": "state", "access": 7, "value_on": "ON", "value_off": "OFF"},
            {"type": "composite", "name": "color_xy", "property": "color", "access": 7},
        ]}]);
        let device = json!({"ieee_address": "0x01", "friendly_name": "ruban", "type": "Router", "supported": true,
            "interview_completed": true, "interview_state": "SUCCESSFUL",
            "definition": {"vendor": "V", "model": "M", "exposes": exposes}});
        let units = serde_json::from_value::<Announced>(device).unwrap().units();
        let channel = &units[0].channels[&Capability::Color];
        let color =
            |hue, saturation| Color { hue: Hue::new(hue).unwrap(), saturation: Percent::new(saturation).unwrap() };
        assert_eq!(channel.encode(Command::SetColor(color(240, 100))), Some(json!({"hue": 240, "saturation": 100})));
        let read = |value| channel.decode(Capability::Color, &value);
        assert_eq!(read(json!({"hue": 360, "saturation": 80, "x": 0.1})), Some(State::Color(color(0, 80))));
        // Les coins de sRGB, comme une lampe les donne.
        for (x, y, hue) in [(0.64, 0.33, 0), (0.30, 0.60, 120), (0.15, 0.06, 240)] {
            let Some(State::Color(found)) = read(json!({"x": x, "y": y})) else { panic!() };
            assert!(found.is_near(color(hue, 100)), "{found:?}");
        }
        for wrong in [json!({}), json!({"x": 0.3, "y": 0}), json!("rouge"), json!({"hue": 10, "saturation": 400})] {
            assert_eq!(read(wrong), None);
        }
    }

    #[test]
    fn every_brightness_survives_the_round_trip() {
        let units = units("salon/plafonnier");
        let channel = &units[0].channels[&Capability::Brightness];
        for level in 0..=100 {
            let level = Percent::new(level).unwrap();
            let sent = channel.encode(Command::SetBrightness(level)).unwrap();
            assert_eq!(channel.decode(Capability::Brightness, &sent), Some(State::Brightness(level)));
        }
        assert_eq!(channel.encode(Command::SetBrightness(Percent::MAX)), Some(json!(254)));
        assert_eq!(
            channel.decode(Capability::Brightness, &json!(1)),
            Some(State::Brightness(Percent::new(1).unwrap()))
        );
    }

    #[test]
    fn commands_stay_within_the_device_limits() {
        let lamp = units("salon/plafonnier");
        let sent = lamp[0].channels[&Capability::ColorTemperature].encode(Command::SetColorTemperature(Mired::MIN));
        assert_eq!(sent, Some(json!(250)));
        let valve = units("chauffage bureau");
        let channel = &valve[0].channels[&Capability::TargetTemperature];
        let set = |tenths| channel.encode(Command::SetTargetTemperature(Celsius::new(tenths).unwrap()));
        assert_eq!(set(214), Some(json!(21.5)));
        assert_eq!(set(200), Some(json!(20)));
        assert_eq!(set(900), Some(json!(35)));
    }

    #[test]
    fn a_thermostat_tells_its_limits_and_modes() {
        let valve = units("chauffage bureau").remove(0);
        let json = serde_json::to_value(valve.device.thermostat).unwrap();
        assert_eq!(json, json!({"min": 40, "max": 350, "step": 5, "modes": ["off", "auto", "heat"]}));
        let mode = &valve.channels[&Capability::HeatingMode];
        assert_eq!(mode.encode(Command::SetHeatingMode(HeatingMode::Auto)), Some(json!("auto")));
        assert_eq!(mode.decode(Capability::HeatingMode, &json!("off")), Some(State::HeatingMode(HeatingMode::Off)));
        assert_eq!(mode.decode(Capability::HeatingMode, &json!("cool")), None);
        let heating = &valve.channels[&Capability::Heating];
        assert_eq!(heating.decode(Capability::Heating, &json!("heat")), Some(State::Heating(true)));
        assert_eq!(heating.decode(Capability::Heating, &json!("idle")), Some(State::Heating(false)));
    }

    #[test]
    fn a_bolt_can_be_jammed() {
        let door = units("porte").remove(0);
        let jammed = &door.channels[&Capability::LockJammed];
        let read = |value| jammed.decode(Capability::LockJammed, &json!(value));
        assert_eq!(read("not_fully_locked"), Some(State::LockJammed(true)));
        assert_eq!(read("locked"), Some(State::LockJammed(false)));
    }

    #[test]
    fn buttons_announce_their_actions() {
        let remote = units("telecommande").remove(0);
        assert!(remote.device.actions.contains("brightness_move_up"));
        assert!(units("meteo").remove(0).device.actions.is_empty());
    }

    #[test]
    fn safety_sensors_are_read() {
        let device: Announced = serde_json::from_value(json!({
            "ieee_address": "0x1", "friendly_name": "cave", "type": "EndDevice",
            "definition": {"exposes": [
                {"type": "binary", "name": "smoke", "property": "smoke", "access": 1, "value_on": true, "value_off": false},
                {"type": "binary", "name": "water_leak", "property": "water_leak", "access": 1, "value_on": true, "value_off": false},
                {"type": "numeric", "name": "illuminance", "property": "illuminance", "access": 1}
            ]}
        }))
        .unwrap();
        let unit = device.units().remove(0);
        let read = |capability, value| unit.channels[&capability].decode(capability, &value);
        assert_eq!(read(Capability::Smoke, json!(true)), Some(State::Smoke(true)));
        assert_eq!(read(Capability::WaterLeak, json!(false)), Some(State::WaterLeak(false)));
        assert_eq!(read(Capability::Illuminance, json!(120)), Some(State::Illuminance(Lux::new(120).unwrap())));
    }

    #[test]
    fn smoke_is_read_in_every_form() {
        let choice =
            |name| json!({"type": "enum", "name": name, "property": name, "access": 1, "values": ["alarm", "normal"]});
        let binary = json!({"type": "binary", "name": "smoke_alarm_1", "property": "smoke_alarm_1", "access": 1, "value_on": true, "value_off": false});
        for (expose, smoke, clear) in [
            (choice("smoke_state"), json!("alarm"), json!("normal")),
            (choice("smoke_sensor_state"), json!("alarm"), json!("normal")),
            (binary, json!(true), json!(false)),
        ] {
            let device = json!({"ieee_address": "0x1", "friendly_name": "cave", "type": "EndDevice", "definition": {"exposes": [expose]}});
            let unit = serde_json::from_value::<Announced>(device).unwrap().units().remove(0);
            let read = |value| unit.channels[&Capability::Smoke].decode(Capability::Smoke, &value);
            assert_eq!(read(smoke), Some(State::Smoke(true)));
            assert_eq!(read(clear), Some(State::Smoke(false)));
            assert_eq!(read(json!("unknown")), None);
        }
    }

    #[test]
    fn a_huge_remote_keeps_the_first_actions() {
        let values: Vec<_> = (0..800).map(|button| format!("{button:03}_single")).collect();
        let device = json!({"ieee_address": "0x1", "friendly_name": "clavier", "type": "EndDevice", "definition": {"exposes": [
            {"type": "enum", "name": "action", "property": "action", "access": 1, "values": values},
        ]}});
        let actions = serde_json::from_value::<Announced>(device).unwrap().units().remove(0).device.actions;
        assert_eq!(actions.len(), MAX_ACTIONS);
        assert!(actions.contains("000_single"));
    }
}
