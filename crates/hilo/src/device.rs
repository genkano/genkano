//! Un appareil Hilo : ce qu'il est, ce qu'il a dit, et ce que la maison en voit.

use std::collections::BTreeSet;
use std::num::NonZeroU16;

use genkano_model::{Capability, Celsius, Color, Device, DeviceId, Hue, Mired, Percent, State, Thermostat, Watts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Le pas d'une consigne, en dixièmes de degré.
pub(crate) const STEP: i16 = 5;
/// Les limites d'un thermostat qui ne donne pas les siennes.
const COLDEST: i16 = 50;
const WARMEST: i16 = 300;
const MAX_NAME: usize = 60;
/// Des prises que Hilo range parmi les interrupteurs de lumière.
const OUTLETS: [&str; 5] = ["42405", "43094", "43095", "43100", "45853"];
/// Des modèles qui annoncent une puissance sans savoir la mesurer.
const UNMETERED: [&str; 5] = ["43076", "43080", "43094", "43100", "TH6250WF"];

/// Ce qu'est un appareil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// Une plinthe ou un plancher.
    Thermostat,
    /// Un système central, qui climatise parfois. Il refuse une consigne seule.
    Central,
    Light,
    /// Une prise, une charge ou un chauffe-eau.
    Switch,
    /// Une borne de recharge, qui se lit seulement.
    Charger,
    /// Une station météo.
    Weather,
}

/// Un appareil de la liste donnée par le service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Listed {
    /// Le numéro qui sert à le commander.
    pub(crate) id: u64,
    /// Le nom qui le retrouve parmi les valeurs.
    pub(crate) hilo_id: String,
    pub(crate) name: String,
    pub(crate) kind: Kind,
    /// Il mesure ce qu'il consomme.
    pub(crate) metered: bool,
    /// Ce qu'il annonce savoir faire, comme `Intensity`.
    pub(crate) attributes: BTreeSet<String>,
}

impl Listed {
    /// Lit un appareil. Rend `None` pour ce que la maison ne montre pas, comme la
    /// passerelle ou le compteur général, qui compterait chaque watt deux fois.
    pub(crate) fn read(raw: &Value) -> Option<Self> {
        let text = |name: &str| raw[name].as_str().unwrap_or_default().trim();
        let model = text("modelNumber").trim_start_matches("Model_");
        let kind = match text("type") {
            "LightSwitch" | "LightDimmer" if OUTLETS.contains(&model) => Kind::Switch,
            "Thermostat" | "FloorThermostat" | "MysaThermostat" | "SinopeThermostat" | "SinopeFloorThermostat" => {
                Kind::Thermostat
            }
            "Thermostat24V" | "TCC24V" | "Sinope24V" => Kind::Central,
            "ColorBulb" | "WhiteBulb" | "LightDimmer" | "LightSwitch" => Kind::Light,
            "Outlet" | "Ccr" | "Cee" | "SinopeWaterHeater" => Kind::Switch,
            "ChargingPoint" => Kind::Charger,
            "IndoorWeatherStation" | "OutdoorWeatherStation" => Kind::Weather,
            _ => return None,
        };
        // Le numéro 0 est celui des appareils sans numéro, et 1 celui du compteur.
        let id = raw["id"].as_u64().filter(|&id| id > 1)?;
        let name: String = text("name").chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
        // Une liste, ou ses éléments dans un seul texte.
        let list = match &raw["supportedAttributesList"] {
            Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
            other => other.as_str().unwrap_or_default().split(',').collect::<Vec<_>>(),
        };
        let list = list.into_iter().map(str::trim);
        Some(Self {
            id,
            hilo_id: text("hiloId").to_owned(),
            name: if name.is_empty() { format!("Hilo {id}") } else { name },
            kind,
            metered: !UNMETERED.contains(&model),
            attributes: list.filter(|one| !one.is_empty() && *one != "None").map(str::to_owned).collect(),
        })
    }
}

/// Ce qu'un appareil a dit. Chaque source n'en donne qu'une partie.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Values {
    pub(crate) offline: Option<bool>,
    pub(crate) temperature: Option<Celsius>,
    pub(crate) target: Option<Celsius>,
    pub(crate) coldest: Option<Celsius>,
    pub(crate) warmest: Option<Celsius>,
    pub(crate) humidity: Option<Percent>,
    pub(crate) power: Option<Watts>,
    pub(crate) heating: Option<bool>,
    pub(crate) on: Option<bool>,
    pub(crate) level: Option<Percent>,
    pub(crate) hue: Option<Hue>,
    pub(crate) saturation: Option<Percent>,
    pub(crate) white: Option<Mired>,
    /// Le mode d'un système central, dans les mots de Hilo.
    pub(crate) mode: Option<String>,
    pub(crate) cool: Option<f64>,
}

/// Une valeur de capteur, ramenée dans les bornes de la maison.
fn whole(value: f64, min: i64, max: i64) -> Option<i64> {
    #[expect(clippy::cast_possible_truncation, reason = "ramené dans les bornes juste avant")]
    value.is_finite().then(|| value.round().clamp(min as f64, max as f64) as i64)
}

pub(crate) fn celsius(value: f64) -> Option<Celsius> {
    Celsius::try_from(whole(value * 10.0, -500, 1000)?).ok()
}

/// Un thermostat sans capteur d'humidité donne toujours 0.
pub(crate) fn humidity(value: f64) -> Option<Percent> {
    percent(value).filter(|value| *value > Percent::MIN)
}

pub(crate) fn percent(value: f64) -> Option<Percent> {
    Percent::try_from(whole(value, 0, 100)?).ok()
}

pub(crate) fn watts(value: f64) -> Option<Watts> {
    Watts::try_from(whole(value, 0, Watts::MAX.get().into())?).ok()
}

pub(crate) fn hue(value: f64) -> Option<Hue> {
    Hue::try_from(whole(value, 0, 360)? % 360).ok()
}

/// De kelvins en mireds. Une ampoule en couleur donne 0.
pub(crate) fn mired(kelvin: f64) -> Option<Mired> {
    let known = kelvin.is_finite() && kelvin > 0.0;
    known.then(|| whole(1_000_000.0 / kelvin, 153, 500)).flatten().and_then(|mired| Mired::try_from(mired).ok())
}

/// Le chemin inverse, en kelvins entiers.
pub(crate) fn kelvin(mired: Mired) -> u32 {
    let mired = u32::from(mired.get());
    (1_000_000 + mired / 2) / mired
}

pub(crate) fn is_heating(state: &str) -> bool {
    state.to_ascii_uppercase().starts_with("HEAT")
}

impl Values {
    /// Ajoute ce qu'une source vient de dire.
    pub(crate) fn merge(&mut self, new: Self) {
        macro_rules! newest {
            ($($field:ident),*) => { $(if new.$field.is_some() { self.$field = new.$field; })* };
        }
        newest!(
            offline,
            temperature,
            target,
            coldest,
            warmest,
            humidity,
            power,
            heating,
            on,
            level,
            hue,
            saturation,
            white,
            mode,
            cool
        );
    }

    /// Un appareil qui climatise n'a pas de consigne de chauffage.
    pub(crate) fn is_cooling(&self) -> bool {
        self.mode.as_ref().is_some_and(|mode| mode.to_ascii_uppercase().starts_with("COOL"))
    }

    /// Ce que la maison en voit.
    pub(crate) fn states(&self, kind: Kind) -> Vec<State> {
        let heating = match kind {
            // Une plinthe chauffe quand elle consomme.
            Kind::Thermostat => self.power.map(|power| power > Watts::MIN).or(self.heating),
            _ => self.heating,
        };
        let color = self.hue.zip(self.saturation).map(|(hue, saturation)| Color { hue, saturation });
        let all = [
            self.on.map(State::Power),
            self.level.map(State::Brightness),
            self.white.map(State::ColorTemperature),
            color.map(State::Color),
            self.target.map(State::TargetTemperature),
            heating.map(State::Heating),
            self.temperature.map(State::Temperature),
            self.humidity.map(State::Humidity),
            self.power.map(State::Consumption),
        ];
        all.into_iter().flatten().collect()
    }
}

/// L'appareil que la maison reçoit, avec ce qu'il a déjà montré.
pub(crate) fn offered(listed: &Listed, values: &Values, shown: &BTreeSet<Capability>) -> Option<Device> {
    use Capability as C;
    let has = |name: &str| listed.attributes.contains(name);
    let possible: &[Capability] = match listed.kind {
        Kind::Thermostat | Kind::Central => {
            &[C::Temperature, C::TargetTemperature, C::Heating, C::Humidity, C::Consumption]
        }
        Kind::Light => &[C::Power, C::Brightness, C::ColorTemperature, C::Color, C::Consumption],
        Kind::Switch => &[C::Power, C::Consumption, C::Temperature],
        Kind::Charger => &[C::Consumption],
        Kind::Weather => &[C::Temperature, C::Humidity],
    };
    let sure = |one: Capability| match (listed.kind, one) {
        (Kind::Thermostat | Kind::Central, C::Temperature | C::TargetTemperature | C::Heating)
        | (Kind::Light | Kind::Switch, C::Power)
        | (Kind::Charger, C::Consumption) => true,
        (Kind::Light, C::Brightness) => has("Intensity"),
        (Kind::Light, C::Color) => has("Hue") && has("Saturation"),
        (Kind::Light, C::ColorTemperature) => has("ColorTemperature"),
        (_, C::Consumption) => has("Power"),
        _ => false,
    };
    let capabilities = possible.iter().copied().filter(|one| sure(*one) || shown.contains(one));
    let capabilities: BTreeSet<_> = capabilities.filter(|one| listed.metered || *one != C::Consumption).collect();
    if capabilities.is_empty() {
        return None;
    }
    let bound = |known: Option<Celsius>, usual| known.or_else(|| Celsius::new(usual).ok());
    let thermostat = matches!(listed.kind, Kind::Thermostat | Kind::Central).then(|| {
        let limits = |min, max| Thermostat::new(min, max, NonZeroU16::new(STEP.unsigned_abs())?, BTreeSet::new()).ok();
        let own = limits(bound(values.coldest, COLDEST)?, bound(values.warmest, WARMEST)?);
        own.or_else(|| limits(Celsius::new(COLDEST).ok()?, Celsius::new(WARMEST).ok()?))
    });
    Some(Device {
        id: DeviceId::new(listed.id.to_string()).ok()?,
        name: listed.name.clone(),
        placement: None,
        capabilities,
        thermostat: thermostat.flatten(),
        actions: BTreeSet::new(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn listed(kind: &str, attributes: &str) -> Option<Listed> {
        Listed::read(&json!({"id": 42, "hiloId": "urn:42", "name": " Salon\n", "type": kind,
            "supportedAttributesList": attributes}))
    }

    #[test]
    fn only_useful_devices_are_read() {
        let thermostat = listed("Thermostat", "CurrentTemperature, Power, None").unwrap();
        assert_eq!((thermostat.name.as_str(), thermostat.kind), ("Salon", Kind::Thermostat));
        assert_eq!(thermostat.attributes, BTreeSet::from(["CurrentTemperature", "Power"].map(String::from)));
        let array = json!({"id": 8, "type": "LightDimmer", "supportedAttributesList": ["OnOff", "Intensity"]});
        assert!(Listed::read(&array).unwrap().attributes.contains("Intensity"));
        for other in ["Gateway", "Meter", "SmokeDetector", "Tracker", ""] {
            assert_eq!(listed(other, "Power"), None, "{other}");
        }
        assert_eq!(Listed::read(&json!({"id": 1, "type": "Outlet"})), None);
        assert_eq!(Listed::read(&json!({"id": "a", "type": "Outlet"})), None);
        let outlet = json!({"id": 7, "type": "LightSwitch", "modelNumber": "Model_45853"});
        let outlet = Listed::read(&outlet).unwrap();
        assert_eq!((outlet.name.as_str(), outlet.kind), ("Hilo 7", Kind::Switch));
    }

    #[test]
    fn a_device_shows_what_it_has() {
        use Capability as C;
        let offer = |kind: &str, attributes: &str, shown: &[Capability]| {
            let device = offered(&listed(kind, attributes)?, &Values::default(), &shown.iter().copied().collect())?;
            Some(device.capabilities.into_iter().collect::<Vec<_>>())
        };
        let heat = [C::TargetTemperature, C::Heating, C::Temperature];
        assert_eq!(offer("Thermostat", "", &[]).unwrap(), heat);
        let more = offer("Thermostat", "Power", &[C::Humidity]).unwrap();
        assert!(more.contains(&C::Consumption) && more.contains(&C::Humidity));
        assert_eq!(offer("LightDimmer", "OnOff, Intensity", &[]).unwrap(), [C::Power, C::Brightness]);
        assert_eq!(offer("LightSwitch", "OnOff", &[]).unwrap(), [C::Power]);
        // Une station qui n'a rien dit n'a rien à montrer.
        assert_eq!(offer("IndoorWeatherStation", "Noise", &[]), None);
    }

    #[test]
    fn numbers_stay_in_bounds() {
        assert_eq!(celsius(21.46).unwrap().get(), 215);
        assert_eq!(celsius(f64::NAN), None);
        assert_eq!(watts(90_000.0), Some(Watts::MAX));
        assert_eq!(hue(360.0).unwrap().get(), 0);
        assert_eq!(humidity(0.0), None);
        assert_eq!(mired(0.0), None);
        let warm = Mired::new(370).unwrap();
        assert_eq!(mired(kelvin(warm).into()), Some(warm));
    }

    #[test]
    fn impossible_limits_are_replaced() {
        let values = Values { coldest: celsius(30.0), warmest: celsius(5.0), ..Values::default() };
        let device = offered(&listed("Thermostat", "").unwrap(), &values, &BTreeSet::new()).unwrap();
        let (min, max) = device.thermostat.unwrap().range();
        assert_eq!((min.get(), max.get()), (50, 300));
    }
}
