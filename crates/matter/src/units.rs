//! Traduit un appareil Matter vers le modèle.
//!
//! Un appareil Matter est fait de points d'accès numérotés, qui portent des
//! groupes de fonctions, qui portent des attributs.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use genkano_model::{
    Capability, Celsius, Color, Command, Device, DeviceId, HeatingMode, Hue, Lux, Mired, Percent, State, Thermostat,
    Vacuum, VacuumOrder, Watts,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::buttons::{SWITCH, gestures};

const ON_OFF: u32 = 6;
const LEVEL: u32 = 8;
const DESCRIPTOR: u32 = 29;
const BASIC: u32 = 40;
const POWER_SOURCE: u32 = 47;
const BRIDGED: u32 = 57;
const BOOLEAN: u32 = 69;
const SMOKE_CO: u32 = 92;
const RUN_MODE: u32 = 84;
const VACUUM_STATE: u32 = 97;
const ELECTRICAL_POWER: u32 = 144;
const DOOR_LOCK: u32 = 257;
const COVER: u32 = 258;
const THERMOSTAT: u32 = 513;
const COLOR: u32 = 768;
const ILLUMINANCE: u32 = 1024;
const TEMPERATURE: u32 = 1026;
const HUMIDITY: u32 = 1029;
const OCCUPANCY: u32 = 1030;

/// L'attribut qui liste les fonctions facultatives d'un groupe.
const FEATURES: u32 = 65532;
/// L'attribut qui liste les commandes acceptées par un groupe.
const COMMANDS: u32 = 65529;

const BRIDGED_NODE: u64 = 19;
const CONTACT_SENSOR: u64 = 21;
const SPEAKER: u64 = 34;
const WATER_LEAK_DETECTOR: u64 = 67;
/// Lampes et prises à intensité réglable. Ailleurs, le niveau peut être un volume.
const DIMMABLE: [u64; 5] = [257, 267, 268, 269, 272];

/// Ce qu'un mode d'aspirateur veut dire.
const IDLE: u64 = 0x4000;
const CLEANING: u64 = 0x4001;

/// Ce que fait un aspirateur.
const STOPPED: i64 = 0;
const RUNNING: i64 = 1;
const PAUSED: i64 = 2;
const ERROR: i64 = 3;
const SEEKING_CHARGER: i64 = 64;
const CHARGING: i64 = 65;
const DOCKED: i64 = 66;
const EMPTYING_BIN: i64 = 67;
const CLEANING_MOP: i64 = 68;
const FILLING_TANK: i64 = 69;
const UPDATING_MAPS: i64 = 70;

/// Ses commandes, et leurs numéros.
const PAUSE: u64 = 0;
const RESUME: u64 = 3;
const GO_HOME: u64 = 128;

const HEATING: u64 = 1;
const AUTO: u64 = 1 << 5;
const HUE_SATURATION: u64 = 1;
/// Le mode d'une lampe de couleur réglée en blanc.
const WHITE: i64 = 2;
const COLOR_TEMPERATURE: u64 = 1 << 4;

/// L'écart entre deux consignes de chauffage, en dixièmes de degré.
const HEATING_STEP: u16 = 5;

/// L'adresse d'un attribut : point d'accès, groupe, attribut.
pub(crate) type Path = (u16, u32, u32);

/// Un appareil décrit par le serveur.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Described {
    pub node_id: u64,
    pub available: bool,
    pub attributes: Attributes,
}

/// Les groupes de fonctions lus ici. Un appareil en a bien d'autres, inutiles à
/// garder en mémoire.
const KNOWN: [u32; 20] = [
    ON_OFF,
    LEVEL,
    DESCRIPTOR,
    BASIC,
    POWER_SOURCE,
    BRIDGED,
    SWITCH,
    BOOLEAN,
    SMOKE_CO,
    RUN_MODE,
    VACUUM_STATE,
    ELECTRICAL_POWER,
    DOOR_LOCK,
    COVER,
    THERMOSTAT,
    COLOR,
    ILLUMINANCE,
    TEMPERATURE,
    HUMIDITY,
    OCCUPANCY,
];

/// Les attributs utiles d'un appareil physique. Une adresse illisible est ignorée.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(from = "BTreeMap<String, Value>")]
pub(crate) struct Attributes(BTreeMap<Path, Value>);

impl From<BTreeMap<String, Value>> for Attributes {
    fn from(raw: BTreeMap<String, Value>) -> Self {
        Self(
            raw.into_iter()
                .filter_map(|(path, value)| Some((read_path(&path)?, value)))
                .filter(|((_, cluster, _), _)| KNOWN.contains(cluster))
                .collect(),
        )
    }
}

/// Lit une adresse comme `1/6/0`.
pub(crate) fn read_path(text: &str) -> Option<Path> {
    let mut parts = text.split('/');
    let path = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(path)
}

impl Attributes {
    pub fn set(&mut self, path: Path, value: Value) {
        if KNOWN.contains(&path.1) {
            self.0.insert(path, value);
        }
    }

    fn get(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<&Value> {
        self.0.get(&(endpoint, cluster, attribute)).filter(|value| !value.is_null())
    }

    fn number(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<i64> {
        self.get(endpoint, cluster, attribute)?.as_i64()
    }

    fn text(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<&str> {
        self.get(endpoint, cluster, attribute)?.as_str().map(str::trim).filter(|text| !text.is_empty())
    }

    pub fn features(&self, endpoint: u16, cluster: u32) -> u64 {
        self.get(endpoint, cluster, FEATURES).and_then(Value::as_u64).unwrap_or_default()
    }

    /// Ce groupe accepte cette commande.
    fn can(&self, endpoint: u16, cluster: u32, command: u64) -> bool {
        let accepted = self.get(endpoint, cluster, COMMANDS).and_then(Value::as_array);
        accepted.is_some_and(|accepted| accepted.iter().any(|one| one.as_u64() == Some(command)))
    }

    /// Le premier mode de l'aspirateur qui a ce sens. Chaque marque les numérote à sa façon.
    fn run_mode(&self, endpoint: u16, meaning: u64) -> Option<&Value> {
        let modes = self.get(endpoint, RUN_MODE, 0)?.as_array()?;
        modes.iter().find(|mode| means(mode, meaning))?.get("1")
    }

    /// Il fait le ménage, même arrêté un moment à sa base.
    fn is_cleaning(&self, endpoint: u16) -> bool {
        let current = self.get(endpoint, RUN_MODE, 1);
        let modes = self.get(endpoint, RUN_MODE, 0).and_then(Value::as_array);
        modes.into_iter().flatten().any(|mode| mode.get("1") == current && means(mode, CLEANING))
    }

    /// L'attribut existe, même si sa valeur n'est pas encore connue.
    fn has(&self, endpoint: u16, cluster: u32, attribute: u32) -> bool {
        self.0.contains_key(&(endpoint, cluster, attribute))
    }

    fn endpoints(&self) -> BTreeSet<u16> {
        self.0.keys().map(|&(endpoint, ..)| endpoint).collect()
    }

    fn list(&self, endpoint: u16, attribute: u32) -> &[Value] {
        self.get(endpoint, DESCRIPTOR, attribute).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    fn has_type(&self, endpoint: u16, wanted: &[u64]) -> bool {
        let types = self.list(endpoint, 0).iter().filter_map(|kind| kind.get("0")?.as_u64());
        types.into_iter().any(|kind| wanted.contains(&kind))
    }

    /// Un point d'accès et tous ceux qui en dépendent.
    fn family(&self, endpoint: u16) -> BTreeSet<u16> {
        let mut family = BTreeSet::new();
        let mut waiting = vec![endpoint];
        while let Some(endpoint) = waiting.pop() {
            if family.insert(endpoint) {
                let parts = self.list(endpoint, 3).iter().filter_map(Value::as_u64);
                waiting.extend(parts.filter_map(|part| u16::try_from(part).ok()));
            }
        }
        family
    }

    /// Le nom de l'appareil physique, ou celui de son modèle.
    pub fn name(&self) -> String {
        self.label(0, BASIC).unwrap_or("Appareil Matter").to_owned()
    }

    pub fn product(&self) -> Option<String> {
        let words: Vec<_> = [1, 3].into_iter().filter_map(|attribute| self.text(0, BASIC, attribute)).collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    fn label(&self, endpoint: u16, cluster: u32) -> Option<&str> {
        self.text(endpoint, cluster, 5).or_else(|| self.text(endpoint, cluster, 3))
    }

    /// Un pont dit lui-même si un de ses appareils a disparu.
    pub fn reachable(&self, bridged: Option<u16>) -> bool {
        bridged.is_none_or(|endpoint| self.get(endpoint, BRIDGED, 17) != Some(&Value::Bool(false)))
    }

    /// Sa pile la plus basse, et si l'une d'elles est à changer, même derrière un pont.
    pub fn battery(&self) -> (Option<Percent>, bool) {
        let mut lowest: Option<Percent> = None;
        let mut weak = false;
        let behind = |endpoint| self.has_type(endpoint, &[BRIDGED_NODE]);
        for endpoint in self.endpoints() {
            let level = self.battery_level(endpoint);
            // La pile d'un autre appareil n'est pas celle du pont.
            lowest = [lowest, level.filter(|_| !behind(endpoint))].into_iter().flatten().min();
            weak |= match self.number(endpoint, POWER_SOURCE, 14) {
                Some(warning) => warning > 0,
                None => level.is_some_and(|level| level.get() < 15),
            };
        }
        (lowest, weak)
    }

    /// Matter compte la charge en demi-pour cent.
    fn battery_level(&self, endpoint: u16) -> Option<Percent> {
        percent(self.number(endpoint, POWER_SOURCE, 12)? as f64 / 2.0)
    }
}

fn means(mode: &Value, meaning: u64) -> bool {
    let tags = mode.get("2").and_then(Value::as_array);
    tags.into_iter().flatten().any(|tag| tag.get("1").and_then(Value::as_u64) == Some(meaning))
}

/// Un changement de cet attribut peut changer les appareils eux-mêmes : leur
/// nom, leurs parties ou leurs limites.
pub(crate) fn is_structural((_, cluster, attribute): Path) -> bool {
    match cluster {
        DESCRIPTOR | BASIC => true,
        BRIDGED => attribute != 17,
        THERMOSTAT => matches!(attribute, 3 | 4 | 21 | 22),
        _ => attribute == FEATURES,
    }
}

/// Un appareil du modèle et l'origine de ses capacités.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unit {
    pub device: Device,
    /// Le point d'accès et le groupe de fonctions de chaque capacité.
    sources: BTreeMap<Capability, (u16, u32)>,
    /// Ses boutons, et ce qui les distingue quand il y en a plusieurs.
    pub buttons: BTreeMap<u16, String>,
    /// Son point d'accès, s'il est derrière un pont.
    pub bridged: Option<u16>,
}

/// Ce qu'il faut envoyer pour exécuter une commande.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Invoke { endpoint: u16, cluster: u32, command: &'static str, payload: Value, timed: bool },
    Write { path: Path, value: Value },
}

/// Les appareils du modèle d'un appareil physique. `prefix` rend leurs
/// identifiants uniques.
///
/// Les capteurs d'un même boîtier forment un seul appareil. Une prise double en
/// donne deux, car chacune s'allume seule.
pub(crate) fn units(prefix: &str, attributes: &Attributes) -> Vec<Unit> {
    let mut own = attributes.endpoints();
    let bridged: Vec<_> = own.iter().copied().filter(|&point| attributes.has_type(point, &[BRIDGED_NODE])).collect();
    let mut units = Vec::new();
    let mut behind = Vec::new();
    for root in bridged {
        let family = attributes.family(root);
        own.retain(|endpoint| !family.contains(endpoint));
        let name = attributes.label(root, BRIDGED).map_or_else(|| attributes.name(), str::to_owned);
        behind.extend(group(prefix, &name, &family, Some(root), attributes));
    }
    units.extend(group(prefix, &attributes.name(), &own, None, attributes));
    units.extend(behind);
    units
}

#[derive(Default)]
struct Draft {
    endpoint: u16,
    sources: BTreeMap<Capability, (u16, u32)>,
    buttons: BTreeMap<u16, String>,
}

fn group(
    prefix: &str,
    name: &str,
    endpoints: &BTreeSet<u16>,
    bridged: Option<u16>,
    attributes: &Attributes,
) -> Vec<Unit> {
    let mut drafts: Vec<Draft> = Vec::new();
    // Le point 0 décrit tout l'appareil. Sa pile rejoint donc un appareil existant.
    let ordered = endpoints.iter().copied().filter(|&point| point > 0).chain(endpoints.get(&0).copied());
    for endpoint in ordered {
        let found = capabilities(endpoint, attributes);
        if found.is_empty() {
            continue;
        }
        let controls = |sources: &BTreeMap<Capability, _>| sources.keys().any(|&capability| is_command(capability));
        let fits = |draft: &&mut Draft| {
            let distinct = found.keys().all(|capability| !draft.sources.contains_key(capability));
            distinct && !(controls(&draft.sources) && controls(&found))
        };
        match drafts.iter_mut().find(fits) {
            Some(draft) => draft.sources.extend(found),
            None => drafts.push(Draft { endpoint, sources: found, ..Draft::default() }),
        }
    }
    let buttons: Vec<_> = endpoints.iter().copied().filter(|&point| attributes.has(point, SWITCH, 1)).collect();
    if let Some(&first) = buttons.first() {
        if drafts.is_empty() {
            drafts.push(Draft { endpoint: first, ..Draft::default() });
        }
        let label = |index: usize| if buttons.len() > 1 { format!("{}_", index + 1) } else { String::new() };
        drafts[0].buttons = buttons.iter().enumerate().map(|(index, &endpoint)| (endpoint, label(index))).collect();
    }

    let several = drafts.len() > 1;
    let units = drafts.into_iter().enumerate().filter_map(|(index, Draft { endpoint, sources, buttons })| {
        let actions = buttons.iter().flat_map(|(&button, label)| {
            let most = attributes.number(button, SWITCH, 2).and_then(|most| u64::try_from(most).ok()).unwrap_or(2);
            let gestures = gestures(attributes.features(button, SWITCH), most);
            gestures.into_iter().map(move |gesture| format!("{label}{gesture}"))
        });
        let device = Device {
            id: DeviceId::new(format!("{prefix}-{endpoint}")).ok()?,
            name: if several { format!("{name} {}", index + 1) } else { name.to_owned() },
            placement: None,
            capabilities: sources.keys().copied().collect(),
            thermostat: sources
                .get(&Capability::TargetTemperature)
                .and_then(|&(endpoint, _)| thermostat(endpoint, attributes)),
            actions: actions.collect(),
        };
        Some(Unit { device, sources, buttons, bridged })
    });
    units.collect()
}

/// Ce qu'un point d'accès sait faire.
fn capabilities(endpoint: u16, attributes: &Attributes) -> BTreeMap<Capability, (u16, u32)> {
    use Capability as C;
    let has = |cluster, attribute| attributes.has(endpoint, cluster, attribute);
    let feature = |cluster, bit| attributes.features(endpoint, cluster) & bit != 0;
    let kind = |kinds: &[u64]| attributes.has_type(endpoint, kinds);
    let heats = has(THERMOSTAT, 18) && feature(THERMOSTAT, HEATING);
    let found = [
        (C::Power, ON_OFF, has(ON_OFF, 0) && !kind(&[SPEAKER])),
        (C::Brightness, LEVEL, has(LEVEL, 0) && kind(&DIMMABLE)),
        (C::ColorTemperature, COLOR, has(COLOR, 7) && feature(COLOR, COLOR_TEMPERATURE)),
        (C::Color, COLOR, has(COLOR, 0) && has(COLOR, 1) && feature(COLOR, HUE_SATURATION)),
        (C::CoverPosition, COVER, has(COVER, 14)),
        (C::TargetTemperature, THERMOSTAT, heats),
        (C::HeatingMode, THERMOSTAT, heats && has(THERMOSTAT, 28)),
        (C::Heating, THERMOSTAT, heats && has(THERMOSTAT, 41)),
        (C::Lock, DOOR_LOCK, has(DOOR_LOCK, 0)),
        (C::LockJammed, DOOR_LOCK, has(DOOR_LOCK, 0)),
        (C::Vacuum, VACUUM_STATE, has(VACUUM_STATE, 4) && has(RUN_MODE, 0)),
        (C::Temperature, THERMOSTAT, has(THERMOSTAT, 0)),
        // Un capteur dédié passe avant celui du thermostat.
        (C::Temperature, TEMPERATURE, has(TEMPERATURE, 0)),
        (C::Humidity, HUMIDITY, has(HUMIDITY, 0)),
        (C::Occupancy, OCCUPANCY, has(OCCUPANCY, 0)),
        (C::Contact, BOOLEAN, has(BOOLEAN, 0) && kind(&[CONTACT_SENSOR])),
        (C::WaterLeak, BOOLEAN, has(BOOLEAN, 0) && kind(&[WATER_LEAK_DETECTOR])),
        (C::Smoke, SMOKE_CO, has(SMOKE_CO, 1) && feature(SMOKE_CO, 1)),
        (C::CarbonMonoxide, SMOKE_CO, has(SMOKE_CO, 2) && feature(SMOKE_CO, 2)),
        (C::Illuminance, ILLUMINANCE, has(ILLUMINANCE, 0)),
        (C::Consumption, ELECTRICAL_POWER, has(ELECTRICAL_POWER, 8)),
        (C::Battery, POWER_SOURCE, has(POWER_SOURCE, 12)),
    ];
    let present = found.into_iter().filter(|(.., present)| *present);
    present.map(|(capability, cluster, _)| (capability, (endpoint, cluster))).collect()
}

fn is_command(capability: Capability) -> bool {
    matches!(
        capability,
        Capability::Power
            | Capability::Brightness
            | Capability::ColorTemperature
            | Capability::Color
            | Capability::CoverPosition
            | Capability::TargetTemperature
            | Capability::HeatingMode
            | Capability::Lock
            | Capability::Vacuum
    )
}

/// Les limites du chauffage : celles qui sont réglées, sinon celles du matériel,
/// sinon des valeurs courantes.
fn thermostat(endpoint: u16, attributes: &Attributes) -> Option<Thermostat> {
    let limit = |set, hardware, usual| {
        let known =
            [set, hardware].into_iter().find_map(|attribute| attributes.number(endpoint, THERMOSTAT, attribute));
        known.and_then(celsius).or(Celsius::new(usual).ok())
    };
    let mut modes = BTreeSet::new();
    if attributes.has(endpoint, THERMOSTAT, 28) {
        modes.extend([HeatingMode::Off, HeatingMode::Heat]);
        if attributes.features(endpoint, THERMOSTAT) & AUTO != 0 {
            modes.insert(HeatingMode::Auto);
        }
    }
    Thermostat::new(limit(21, 3, 70)?, limit(22, 4, 300)?, NonZeroU16::new(HEATING_STEP)?, modes).ok()
}

impl Unit {
    /// Toutes les valeurs connues. Une valeur absente ou impossible est ignorée.
    pub fn states(&self, attributes: &Attributes) -> Vec<State> {
        self.sources.iter().filter_map(|(&capability, &source)| state(capability, source, attributes)).collect()
    }

    /// Ce qu'il faut envoyer, et la valeur attendue en retour.
    pub fn prepare(&self, command: Command, attributes: &Attributes) -> Option<(Action, State)> {
        // Une luminosité nulle éteint la lampe, qui garde son dernier réglage.
        let command = match command {
            Command::SetBrightness(Percent::MIN) if self.sources.contains_key(&Capability::Power) => {
                Command::SetPower(false)
            }
            // Chaque lampe a ses limites, et les atteint sans dire qu'elle a arrondi.
            Command::SetColorTemperature(mired) => {
                let limit = |attribute, usual: Mired| {
                    let endpoint = self.sources.get(&Capability::ColorTemperature)?.0;
                    let known = attributes.number(endpoint, COLOR, attribute)?;
                    Some(Mired::try_from(known).unwrap_or(usual))
                };
                let (coldest, warmest) = (limit(16395, Mired::MIN), limit(16396, Mired::MAX));
                let mired = coldest.map_or(mired, |coldest| mired.max(coldest));
                Command::SetColorTemperature(warmest.map_or(mired, |warmest| mired.min(warmest)))
            }
            command => command,
        };
        let &(endpoint, cluster) = self.sources.get(&command.target_state().capability())?;
        let invoke = |command, payload| Action::Invoke { endpoint, cluster, command, payload, timed: false };
        let write = |attribute, value| Action::Write { path: (endpoint, cluster, attribute), value };
        // Le réglage part tout de suite, même si la lampe est éteinte.
        let at_once = |name: &str, value: Value| json!({name: value, "transitionTime": 0, "optionsMask": 1, "optionsOverride": 1});
        let action = match command {
            Command::SetPower(on) => invoke(if on { "On" } else { "Off" }, json!({})),
            Command::SetBrightness(level) => {
                let level = (f64::from(level.get()) * 2.54).round() as u8;
                invoke("MoveToLevelWithOnOff", at_once("level", level.max(1).into()))
            }
            Command::SetColorTemperature(mired) => {
                invoke("MoveToColorTemperature", at_once("colorTemperatureMireds", mired.get().into()))
            }
            Command::SetColor(Color { hue, saturation }) => {
                let hue = (f64::from(hue.get()) / 360.0 * 254.0).round() as u8;
                let saturation = (f64::from(saturation.get()) * 2.54).round() as u8;
                let mut payload = at_once("hue", hue.into());
                payload["saturation"] = saturation.into();
                invoke("MoveToHueAndSaturation", payload)
            }
            Command::SetCoverPosition(open) => {
                let closed = u16::from(100 - open.get()) * 100;
                invoke("GoToLiftPercentage", json!({"liftPercent100thsValue": closed}))
            }
            Command::SetTargetTemperature(target) => write(18, (i32::from(target.get()) * 10).into()),
            Command::SetHeatingMode(mode) => write(28, heating_mode_number(mode).into()),
            Command::SetLock(locked) => Action::Invoke {
                endpoint,
                cluster,
                command: if locked { "LockDoor" } else { "UnlockDoor" },
                payload: json!({}),
                // Matter exige un délai court pour une serrure : un ordre rejoué plus tard est refusé.
                timed: true,
            },
            Command::SetVacuum(order) => {
                let can = |command| attributes.can(endpoint, cluster, command);
                let order_mode = |meaning| {
                    let mode = attributes.run_mode(endpoint, meaning)?;
                    let payload = json!({"newMode": mode});
                    Some(Action::Invoke { endpoint, cluster: RUN_MODE, command: "ChangeToMode", payload, timed: false })
                };
                match order {
                    // Choisir de nouveau le même mode ne fait pas repartir un aspirateur en pause.
                    VacuumOrder::Clean if attributes.number(endpoint, cluster, 4) == Some(PAUSED) && can(RESUME) => {
                        invoke("Resume", json!({}))
                    }
                    VacuumOrder::Clean => order_mode(CLEANING)?,
                    VacuumOrder::Pause if can(PAUSE) => invoke("Pause", json!({})),
                    VacuumOrder::Pause => return None,
                    VacuumOrder::Dock if can(GO_HOME) => invoke("GoHome", json!({})),
                    VacuumOrder::Dock => order_mode(IDLE)?,
                }
            }
            Command::SetPlaying(_) | Command::SetVolume(_) => return None,
        };
        Some((action, command.target_state()))
    }
}

/// Lit la valeur d'une capacité.
fn state(capability: Capability, (endpoint, cluster): (u16, u32), attributes: &Attributes) -> Option<State> {
    let number = |attribute| attributes.number(endpoint, cluster, attribute);
    let boolean = |attribute| attributes.get(endpoint, cluster, attribute)?.as_bool();
    Some(match capability {
        Capability::Power => State::Power(boolean(0)?),
        Capability::Brightness => State::Brightness(level(number(0)?)?),
        Capability::ColorTemperature => {
            let (min, max) = (Mired::MIN.get().into(), Mired::MAX.get().into());
            State::ColorTemperature(Mired::try_from(number(7)?.clamp(min, max)).ok()?)
        }
        // En blanc, la lampe garde une ancienne teinte qui n'éclaire pas.
        Capability::Color if number(8) == Some(WHITE) => State::Color(Color::WHITE),
        Capability::Color => State::Color(Color {
            hue: Hue::try_from((number(0)? as f64 / 254.0 * 360.0).round() as i64 % 360).ok()?,
            saturation: percent(number(1)? as f64 / 2.54)?,
        }),
        Capability::CoverPosition => State::CoverPosition(percent(100.0 - number(14)? as f64 / 100.0)?),
        Capability::TargetTemperature => State::TargetTemperature(celsius(number(18)?)?),
        Capability::HeatingMode => State::HeatingMode(match number(28)? {
            0 => HeatingMode::Off,
            1 => HeatingMode::Auto,
            4 | 5 => HeatingMode::Heat,
            _ => return None,
        }),
        Capability::Heating => State::Heating(number(41)? & 1 != 0),
        // Entre deux positions, la serrure n'est ni ouverte ni fermée.
        Capability::Lock => State::Lock(match number(0)? {
            1 => true,
            2 | 3 => false,
            _ => return None,
        }),
        Capability::LockJammed => State::LockJammed(number(0)? == 0),
        Capability::Vacuum => State::Vacuum(match number(4)? {
            RUNNING | UPDATING_MAPS => Vacuum::Cleaning,
            STOPPED | PAUSED => Vacuum::Paused,
            ERROR => Vacuum::Stuck,
            SEEKING_CHARGER => Vacuum::Returning,
            // Laver la serpillière en cours de route fait partie du ménage.
            EMPTYING_BIN | CLEANING_MOP | FILLING_TANK if attributes.is_cleaning(endpoint) => Vacuum::Cleaning,
            CHARGING | DOCKED | EMPTYING_BIN | CLEANING_MOP | FILLING_TANK => Vacuum::Docked,
            _ => return None,
        }),
        Capability::Temperature => State::Temperature(celsius(number(0)?)?),
        Capability::Humidity => State::Humidity(percent(number(0)? as f64 / 100.0)?),
        Capability::Occupancy => State::Occupancy(number(0)? & 1 != 0),
        // Matter dit si le contact est fermé, le modèle si la porte est ouverte.
        Capability::Contact => State::Contact(!boolean(0)?),
        Capability::WaterLeak => State::WaterLeak(boolean(0)?),
        Capability::Smoke => State::Smoke(number(1)? > 0),
        Capability::CarbonMonoxide => State::CarbonMonoxide(number(2)? > 0),
        Capability::Illuminance => {
            // Une échelle logarithmique, où zéro veut dire « trop sombre ».
            let lux = match number(0)? {
                0 => 0.0,
                value => 10_f64.powf((value - 1) as f64 / 10_000.0),
            };
            State::Illuminance(Lux::try_from(lux.round() as i64).ok()?)
        }
        // Un panneau solaire peut rendre du courant : ce n'est pas une consommation.
        Capability::Consumption => {
            State::Consumption(Watts::try_from((number(8)? as f64 / 1000.0).round().max(0.0) as i64).ok()?)
        }
        Capability::Battery => State::Battery(attributes.battery_level(endpoint)?),
        // Les téléviseurs Matter ne sont pas encore reliés.
        Capability::Playing | Capability::Volume => return None,
    })
}

fn heating_mode_number(mode: HeatingMode) -> u8 {
    match mode {
        HeatingMode::Off => 0,
        HeatingMode::Auto => 1,
        HeatingMode::Heat => 4,
    }
}

/// Le plus petit niveau éclaire encore : il ne devient pas 0 %.
fn level(value: i64) -> Option<Percent> {
    percent((value as f64 / 2.54).max(if value > 0 { 1.0 } else { 0.0 }))
}

fn percent(value: f64) -> Option<Percent> {
    Percent::try_from(value.round() as i64).ok()
}

/// Matter compte les températures en centièmes de degré.
fn celsius(hundredths: i64) -> Option<Celsius> {
    Celsius::try_from((hundredths as f64 / 10.0).round() as i64).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une lampe, un pont et un aspirateur, tels que matterjs-server 1.6.2 les décrit. Les
    /// attributs sans usage ici ont été retirés.
    const NODES: &str = include_str!("../tests/nodes.json");

    fn home() -> Vec<(Attributes, Vec<Unit>)> {
        let nodes: Vec<Described> = serde_json::from_str(NODES).unwrap();
        nodes.into_iter().map(|node| (node.attributes.clone(), units("m", &node.attributes))).collect()
    }

    fn attributes(json: Value) -> Attributes {
        serde_json::from_value(json).unwrap()
    }

    fn found(units: &[Unit]) -> Vec<(&str, Vec<Capability>)> {
        units.iter().map(|unit| (unit.device.id.as_str(), unit.sources.keys().copied().collect())).collect()
    }

    #[test]
    fn a_bridge_gives_its_own_devices() {
        let home = home();
        let names: Vec<_> = home.iter().flat_map(|(_, units)| units).map(|unit| unit.device.name.as_str()).collect();
        assert_eq!(names, ["Lampe", "Radiateur", "Volet", "Serrure", "Capteur", "Télécommande", "Aspirateur"]);
        let (attributes, units) = &home[1];
        use Capability as C;
        assert_eq!(
            units[3].states(attributes),
            [
                State::Temperature(Celsius::new(215).unwrap()),
                State::Humidity(Percent::new(48).unwrap()),
                State::Contact(false),
                State::Battery(Percent::new(80).unwrap()),
            ]
        );
        assert_eq!(
            units[0].device.capabilities,
            BTreeSet::from([C::TargetTemperature, C::HeatingMode, C::Temperature])
        );
        assert_eq!(units[1].states(attributes), [State::CoverPosition(Percent::new(70).unwrap())]);
        assert_eq!(units[2].states(attributes), [State::Lock(true), State::LockJammed(false)]);
        assert_eq!(units[4].device.actions.len(), 8);
        assert!(units[4].device.actions.contains("2_double"));
        assert_eq!(attributes.battery(), (None, false));
        let mut worn = attributes.clone();
        worn.set((5, POWER_SOURCE, 14), 1.into());
        assert_eq!(worn.battery(), (None, true));
    }

    #[test]
    fn a_vacuum_is_read_and_controlled() {
        let (attributes, units) = &home()[2];
        let vacuum = &units[0];
        let battery = State::Battery(Percent::new(95).unwrap());
        assert_eq!(vacuum.states(attributes), [State::Vacuum(Vacuum::Docked), battery]);

        let after = |changes: &[(Path, Value)]| {
            let mut attributes = attributes.clone();
            changes.iter().for_each(|(path, value)| attributes.set(*path, value.clone()));
            attributes
        };
        let doing = |attributes: &Attributes| vacuum.states(attributes)[0];
        let at = |state: i64| after(&[((1, VACUUM_STATE, 4), state.into())]);
        for (state, expected) in [
            (STOPPED, Vacuum::Paused),
            (RUNNING, Vacuum::Cleaning),
            (ERROR, Vacuum::Stuck),
            (SEEKING_CHARGER, Vacuum::Returning),
            (CHARGING, Vacuum::Docked),
            (CLEANING_MOP, Vacuum::Docked),
        ] {
            assert_eq!(doing(&at(state)), State::Vacuum(expected), "{state}");
        }
        // Un état propre à la marque ne dit rien.
        assert_eq!(vacuum.states(&at(130)), [battery]);
        let washing = [((1, VACUUM_STATE, 4), CLEANING_MOP.into()), ((1, RUN_MODE, 1), 2.into())];
        assert_eq!(doing(&after(&washing)), State::Vacuum(Vacuum::Cleaning));

        let send = |order, attributes: &Attributes| match vacuum.prepare(Command::SetVacuum(order), attributes) {
            Some((Action::Invoke { command, payload, .. }, _)) => (command, payload),
            other => panic!("{other:?}"),
        };
        assert_eq!(send(VacuumOrder::Clean, attributes), ("ChangeToMode", json!({"newMode": 2})));
        assert_eq!(send(VacuumOrder::Clean, &at(PAUSED)), ("Resume", json!({})));
        assert_eq!(send(VacuumOrder::Pause, &at(RUNNING)), ("Pause", json!({})));
        assert_eq!(send(VacuumOrder::Dock, &at(RUNNING)), ("GoHome", json!({})));
        // Ces commandes sont facultatives.
        let simple = after(&[((1, VACUUM_STATE, COMMANDS), json!([]))]);
        assert_eq!(send(VacuumOrder::Dock, &simple), ("ChangeToMode", json!({"newMode": 1})));
        assert!(vacuum.prepare(Command::SetVacuum(VacuumOrder::Pause), &simple).is_none());
    }

    #[test]
    fn a_lamp_keeps_to_its_limits() {
        let (attributes, units) = &home()[0];
        let send = |command| units[0].prepare(command, attributes).unwrap();
        let (_, expected) = send(Command::SetColorTemperature(Mired::MAX));
        assert_eq!(expected, State::ColorTemperature(Mired::new(454).unwrap()));
        let (action, expected) = send(Command::SetBrightness(Percent::MIN));
        assert!(matches!(action, Action::Invoke { command: "Off", .. }));
        assert_eq!(expected, State::Power(false));
        // Chaque pour cent revient identique.
        for wanted in 1..=100 {
            let wanted = Percent::new(wanted).unwrap();
            let (Action::Invoke { payload, .. }, _) = send(Command::SetBrightness(wanted)) else { panic!() };
            assert_eq!(level(payload["level"].as_i64().unwrap()), Some(wanted));
        }
    }

    #[test]
    fn a_double_plug_gives_two_devices() {
        let plug = json!([{"0": 266, "1": 1}]);
        let double = attributes(json!({
            "0/40/3": "Prise double", "0/47/12": 100,
            "1/6/0": true, "1/29/0": plug, "2/6/0": false, "2/29/0": plug,
            "3/144/8": 60400, "4/144/8": -1200
        }));
        let units = units("m", &double);
        use Capability as C;
        assert_eq!(
            found(&units),
            [("m-1", vec![C::Power, C::Consumption, C::Battery]), ("m-2", vec![C::Power, C::Consumption])]
        );
        assert_eq!(units[1].device.name, "Prise double 2");
        assert!(units[0].states(&double).contains(&State::Consumption(Watts::new(60).unwrap())));
        assert!(units[1].states(&double).contains(&State::Consumption(Watts::MIN)));
    }

    #[test]
    fn safety_sensors_and_light_are_read() {
        let sensors = attributes(json!({
            "1/92/65532": 3, "1/92/1": 2, "1/92/2": 0,
            "2/69/0": true, "2/29/0": [{"0": 67, "1": 1}],
            "3/1024/0": 20001, "4/1030/0": 1
        }));
        let units = units("m", &sensors);
        assert_eq!(units.len(), 1);
        assert_eq!(
            units[0].states(&sensors),
            [
                State::Occupancy(true),
                State::Smoke(true),
                State::CarbonMonoxide(false),
                State::WaterLeak(true),
                State::Illuminance(Lux::new(100).unwrap()),
            ]
        );
    }

    #[test]
    fn unusual_devices_are_not_mistaken_for_lamps() {
        let speaker = attributes(json!({"1/6/0": true, "1/8/0": 90, "1/29/0": [{"0": 34, "1": 1}]}));
        assert!(units("m", &speaker).is_empty());
        // Une serrure entre deux positions, et des valeurs encore inconnues.
        let lock = attributes(json!({"1/257/0": 0, "1/1026/0": null, "x/1/2": 1, "1/2": 1, "1/2/3/4": 1}));
        let units = units("m", &lock);
        assert_eq!(units[0].states(&lock), [State::LockJammed(true)]);
    }

    #[test]
    fn a_pack_of_parts_cannot_loop() {
        let looping = attributes(json!({
            "1/29/0": [{"0": 19, "1": 1}], "1/29/3": [2], "2/29/3": [1, 2], "2/6/0": true, "1/57/5": "Lampe"
        }));
        assert_eq!(found(&units("m", &looping)), [("m-2", vec![Capability::Power])]);
    }
}
