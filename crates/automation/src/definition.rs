use genkano_model::{Command, DeviceId, State};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::SceneId;
use crate::calendar::{Days, Offset, Sun, TimeOfDay};

const MAX_NAME: usize = 100;
/// Déclencheurs, conditions et actions d'une automatisation, tous niveaux compris.
const MAX_PARTS: usize = 500;
/// Niveaux de conditions et de « si » imbriqués.
const MAX_DEPTH: usize = 10;
/// Exécutions en même temps ou en attente.
const MAX_RUNS: u8 = 20;

/// L'automatisation ne peut pas fonctionner telle quelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Invalid {
    /// Le nom est vide ou trop long.
    #[error("le nom doit avoir de 1 à {MAX_NAME} caractères")]
    Name,
    /// Rien ne la lance.
    #[error("il faut au moins un déclencheur")]
    NoTrigger,
    /// Elle ne fait rien.
    #[error("il faut au moins une action")]
    NoAction,
    /// Trop de déclencheurs, de conditions et d'actions.
    #[error("elle dépasse {MAX_PARTS} éléments")]
    TooLong,
    /// Trop de niveaux.
    #[error("elle dépasse {MAX_DEPTH} niveaux imbriqués")]
    TooDeep,
    /// Seul un nombre se compare à un seuil.
    #[error("cette valeur n'a pas de seuil")]
    NotANumber,
    /// La durée est nulle ou dépasse un jour.
    #[error("une durée va de 1 seconde à 24 heures")]
    Duration,
    /// L'heure n'existe pas.
    #[error("une heure s'écrit « 07:30 »")]
    Time,
    /// La plage horaire est vide.
    #[error("les deux heures d'une plage doivent différer")]
    EmptyRange,
    /// Le décalage avec le soleil est trop long.
    #[error("un décalage ne dépasse pas 6 heures")]
    Offset,
    /// La latitude ou la longitude n'existe pas.
    #[error("ces coordonnées n'existent pas")]
    Coordinates,
    /// Le fuseau horaire est inconnu.
    #[error("ce fuseau horaire est inconnu")]
    TimeZone,
    /// Une scène règle deux fois la même chose.
    #[error("une scène ne règle chaque valeur qu'une fois")]
    Twice,
    /// Le nombre d'exécutions est hors limites.
    #[error("le nombre d'exécutions va de 1 à {MAX_RUNS}")]
    Runs,
}

/// Une durée, de 1 seconde à 24 heures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct Seconds(u32);

impl Seconds {
    pub(crate) fn as_ms(self) -> u64 {
        u64::from(self.0) * 1000
    }
}

impl TryFrom<u32> for Seconds {
    type Error = Invalid;

    fn try_from(seconds: u32) -> Result<Self, Invalid> {
        if (1..=24 * 60 * 60).contains(&seconds) { Ok(Self(seconds)) } else { Err(Invalid::Duration) }
    }
}

impl From<Seconds> for u32 {
    fn from(seconds: Seconds) -> Self {
        seconds.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Comparison {
    Equal,
    Above,
    Below,
}

/// Compare la valeur d'une capacité à une autre, de la même capacité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawTest")]
pub struct Test {
    comparison: Comparison,
    #[serde(flatten)]
    state: State,
}

#[derive(Deserialize)]
struct RawTest {
    comparison: Comparison,
    #[serde(flatten)]
    state: State,
}

impl TryFrom<RawTest> for Test {
    type Error = Invalid;

    fn try_from(RawTest { comparison, state }: RawTest) -> Result<Self, Invalid> {
        if comparison != Comparison::Equal && number(state).is_none() {
            return Err(Invalid::NotANumber);
        }
        Ok(Self { comparison, state })
    }
}

impl Test {
    /// La valeur est exactement celle-ci.
    pub fn equal(state: State) -> Self {
        Self { comparison: Comparison::Equal, state }
    }

    /// La valeur dépasse ce seuil.
    pub fn above(state: State) -> Result<Self, Invalid> {
        RawTest { comparison: Comparison::Above, state }.try_into()
    }

    /// La valeur est sous ce seuil.
    pub fn below(state: State) -> Result<Self, Invalid> {
        RawTest { comparison: Comparison::Below, state }.try_into()
    }

    pub(crate) fn state(self) -> State {
        self.state
    }

    pub(crate) fn passes(self, value: State) -> bool {
        match self.comparison {
            Comparison::Equal => value == self.state,
            Comparison::Above => value.capability() == self.state.capability() && number(value) > number(self.state),
            Comparison::Below => value.capability() == self.state.capability() && number(value) < number(self.state),
        }
    }
}

/// La valeur brute d'une capacité qui se mesure.
fn number(state: State) -> Option<i64> {
    match state {
        State::Brightness(value)
        | State::CoverPosition(value)
        | State::Volume(value)
        | State::Humidity(value)
        | State::Battery(value) => Some(value.get().into()),
        State::ColorTemperature(value) => Some(value.get().into()),
        State::TargetTemperature(value) | State::Temperature(value) => Some(value.get().into()),
        State::Illuminance(value) => Some(value.get().into()),
        State::Consumption(value) => Some(value.get().into()),
        State::Power(_)
        | State::Color(_)
        | State::HeatingMode(_)
        | State::Lock(_)
        | State::Playing(_)
        | State::Vacuum(_)
        | State::Heating(_)
        | State::LockJammed(_)
        | State::Occupancy(_)
        | State::Contact(_)
        | State::Smoke(_)
        | State::CarbonMonoxide(_)
        | State::WaterLeak(_) => None,
    }
}

/// Ce qui lance une automatisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Trigger {
    /// Une valeur se met à passer le test. La première valeur connue ne compte
    /// pas : un redémarrage ne lance rien.
    State {
        /// L'appareil surveillé.
        device: DeviceId,
        /// Le test à passer.
        test: Test,
        /// Le temps pendant lequel le test doit rester vrai.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held_s: Option<Seconds>,
    },
    /// Un bouton sert.
    Action {
        /// L'appareil qui porte le bouton.
        device: DeviceId,
        /// L'une de ses actions, par exemple `single`.
        action: String,
    },
    /// Un appareil devient muet ou de nouveau joignable.
    Availability {
        /// L'appareil surveillé.
        device: DeviceId,
        /// `true` pour son retour, `false` pour son silence.
        available: bool,
        /// Le temps pendant lequel il doit le rester.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held_s: Option<Seconds>,
    },
    /// L'horloge passe par une heure.
    Time {
        /// L'heure locale.
        at: TimeOfDay,
        /// Les jours concernés.
        #[serde(default, skip_serializing_if = "Days::every")]
        days: Days,
    },
    /// Le soleil se lève ou se couche. Il faut connaître l'endroit de la maison.
    Sun {
        /// Le lever ou le coucher.
        event: Sun,
        /// Négatif pour se lancer avant.
        #[serde(default)]
        offset_min: Offset,
        /// Les jours concernés.
        #[serde(default, skip_serializing_if = "Days::every")]
        days: Days,
    },
    /// La première personne rentre, ou la dernière part.
    Presence {
        /// `true` pour un retour, `false` pour un départ.
        home: bool,
        /// Le temps pendant lequel cela doit durer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held_s: Option<Seconds>,
    },
}

/// Ce qui doit être vrai pour continuer. La valeur d'un appareil muet est
/// inconnue : ni la condition ni son contraire ne sont alors vrais.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "if", rename_all = "snake_case")]
pub enum Condition {
    /// La valeur actuelle passe le test.
    State {
        /// L'appareil consulté.
        device: DeviceId,
        /// Le test à passer.
        test: Test,
    },
    /// L'heure locale est dans la plage, qui peut passer minuit.
    Time {
        /// Le début, compris.
        after: TimeOfDay,
        /// La fin, non comprise.
        before: TimeOfDay,
        /// Les jours où la plage commence.
        #[serde(default, skip_serializing_if = "Days::every")]
        days: Days,
    },
    /// Le soleil est levé ou couché.
    Sun {
        /// `true` s'il doit être levé.
        up: bool,
    },
    /// Quelqu'un est à la maison, ou personne.
    Presence {
        /// `true` s'il faut quelqu'un.
        home: bool,
    },
    /// Toutes sont vraies.
    All {
        /// Les conditions réunies.
        conditions: Vec<Condition>,
    },
    /// Au moins une est vraie.
    Any {
        /// Les conditions au choix.
        conditions: Vec<Condition>,
    },
    /// Elle est fausse.
    Not {
        /// La condition inversée.
        condition: Box<Condition>,
    },
}

/// Une étape. Les étapes se suivent dans l'ordre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// Envoie une commande, sans attendre que l'appareil la confirme.
    Command {
        /// L'appareil visé.
        device: DeviceId,
        /// L'ordre donné.
        #[serde(flatten)]
        command: Command,
    },
    /// Applique une scène.
    Scene {
        /// La scène voulue.
        scene: SceneId,
    },
    /// Attend avant la suite.
    Wait {
        /// La durée de l'attente.
        seconds: Seconds,
    },
    /// Choisit la suite selon une condition, vérifiée à ce moment.
    If {
        /// La condition vérifiée.
        condition: Condition,
        /// Les étapes si elle est vraie.
        then: Vec<Action>,
        /// Les étapes si elle est fausse ou inconnue.
        #[serde(default, rename = "else", skip_serializing_if = "Vec::is_empty")]
        otherwise: Vec<Action>,
    },
}

/// Que faire d'un déclenchement pendant une exécution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Mode {
    /// L'ignorer.
    #[default]
    Single,
    /// Arrêter l'exécution et recommencer.
    Restart,
    /// Recommencer après elle, avec `max` exécutions au plus, celle-ci comprise.
    Queued {
        /// Le nombre d'exécutions gardées.
        max: u8,
    },
    /// Lancer une autre exécution en même temps, `max` au plus.
    Parallel {
        /// Le nombre d'exécutions simultanées.
        max: u8,
    },
}

/// Une automatisation toujours valide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawAutomation")]
pub struct Automation {
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) mode: Mode,
    pub(crate) triggers: Vec<Trigger>,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) actions: Vec<Action>,
}

#[derive(Deserialize)]
struct RawAutomation {
    name: String,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default)]
    mode: Mode,
    triggers: Vec<Trigger>,
    #[serde(default)]
    conditions: Vec<Condition>,
    actions: Vec<Action>,
}

fn enabled() -> bool {
    true
}

impl TryFrom<RawAutomation> for Automation {
    type Error = Invalid;

    fn try_from(raw: RawAutomation) -> Result<Self, Invalid> {
        let RawAutomation { name, enabled, mode, triggers, conditions, actions } = raw;
        let name = checked_name(&name)?;
        if triggers.is_empty() {
            return Err(Invalid::NoTrigger);
        }
        if actions.is_empty() {
            return Err(Invalid::NoAction);
        }
        if let Mode::Queued { max } | Mode::Parallel { max } = mode
            && !(1..=MAX_RUNS).contains(&max)
        {
            return Err(Invalid::Runs);
        }
        let parts = triggers.len() + count_conditions(&conditions, 1)? + count_actions(&actions, 1)?;
        if parts > MAX_PARTS {
            return Err(Invalid::TooLong);
        }
        Ok(Self { name, enabled, mode, triggers, conditions, actions })
    }
}

impl Automation {
    /// Le nom choisi par la personne.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Seuls le nom, le mode ou l'activation diffèrent.
    pub(crate) fn reads_like(&self, other: &Self) -> bool {
        (&self.triggers, &self.conditions, &self.actions) == (&other.triggers, &other.conditions, &other.actions)
    }

    /// Les scènes qu'elle applique.
    pub fn scenes(&self) -> Vec<SceneId> {
        let mut scenes = Vec::new();
        collect_scenes(&self.actions, &mut scenes);
        scenes
    }
}

fn collect_scenes(actions: &[Action], scenes: &mut Vec<SceneId>) {
    for action in actions {
        match action {
            Action::Scene { scene } => scenes.push(*scene),
            Action::If { then, otherwise, .. } => {
                collect_scenes(then, scenes);
                collect_scenes(otherwise, scenes);
            }
            Action::Command { .. } | Action::Wait { .. } => {}
        }
    }
}

pub(crate) fn checked_name(name: &str) -> Result<String, Invalid> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME { Err(Invalid::Name) } else { Ok(name.to_owned()) }
}

fn count_conditions(conditions: &[Condition], depth: usize) -> Result<usize, Invalid> {
    if depth > MAX_DEPTH {
        return Err(Invalid::TooDeep);
    }
    conditions.iter().try_fold(conditions.len(), |total, condition| {
        let inside = match condition {
            Condition::Time { after, before, .. } if after == before => return Err(Invalid::EmptyRange),
            Condition::State { .. } | Condition::Time { .. } | Condition::Sun { .. } | Condition::Presence { .. } => 0,
            Condition::All { conditions } | Condition::Any { conditions } => count_conditions(conditions, depth + 1)?,
            Condition::Not { condition } => count_conditions(std::slice::from_ref(condition), depth + 1)?,
        };
        Ok(total + inside)
    })
}

fn count_actions(actions: &[Action], depth: usize) -> Result<usize, Invalid> {
    if depth > MAX_DEPTH {
        return Err(Invalid::TooDeep);
    }
    actions.iter().try_fold(actions.len(), |total, action| {
        let inside = match action {
            Action::Command { .. } | Action::Scene { .. } | Action::Wait { .. } => 0,
            Action::If { condition, then, otherwise } => {
                count_conditions(std::slice::from_ref(condition), depth + 1)?
                    + count_actions(then, depth + 1)?
                    + count_actions(otherwise, depth + 1)?
            }
        };
        Ok(total + inside)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn read(value: Value) -> Result<Automation, String> {
        serde_json::from_value(value).map_err(|error| error.to_string())
    }

    fn complete() -> Value {
        json!({
            "name": "Couloir la nuit",
            "enabled": true,
            "mode": {"type": "queued", "max": 3},
            "triggers": [
                {"on": "state", "device": "presence", "test": {"comparison": "equal", "capability": "occupancy", "value": true}, "held_s": 5},
                {"on": "action", "device": "bouton", "action": "single"},
                {"on": "availability", "device": "bouton", "available": false},
                {"on": "time", "at": "07:30", "days": ["monday", "friday"]},
                {"on": "time", "at": "22:00"},
                {"on": "sun", "event": "sunset", "offset_min": -15},
                {"on": "presence", "home": false, "held_s": 600}
            ],
            "conditions": [{"if": "not", "condition": {"if": "any", "conditions": [
                {"if": "state", "device": "climat", "test": {"comparison": "above", "capability": "temperature", "value": -50}},
                {"if": "time", "after": "22:00", "before": "06:00"},
                {"if": "sun", "up": true},
                {"if": "presence", "home": false}
            ]}}],
            "actions": [
                {"do": "command", "device": "lampe", "command": "set_brightness", "value": 30},
                {"do": "wait", "seconds": 60},
                {"do": "scene", "scene": 3},
                {"do": "if",
                 "condition": {"if": "state", "device": "lampe", "test": {"comparison": "equal", "capability": "power", "value": true}},
                 "then": [{"do": "command", "device": "lampe", "command": "set_power", "value": false}]}
            ]
        })
    }

    #[test]
    fn json_survives_a_round_trip() {
        let automation = read(complete()).unwrap();
        assert_eq!(serde_json::to_value(&automation).unwrap(), complete());
    }

    #[test]
    fn what_cannot_work_is_refused() {
        let mut deep = json!({"if": "all", "conditions": []});
        for _ in 0..MAX_DEPTH {
            deep = json!({"if": "not", "condition": deep});
        }
        let wait = json!({"do": "wait", "seconds": 1});
        for (field, value, error) in [
            ("name", json!("  "), Invalid::Name),
            ("name", json!("é".repeat(MAX_NAME + 1)), Invalid::Name),
            ("triggers", json!([]), Invalid::NoTrigger),
            ("actions", json!([]), Invalid::NoAction),
            ("actions", json!([{"do": "wait", "seconds": 0}]), Invalid::Duration),
            ("actions", json!([{"do": "wait", "seconds": 86_401}]), Invalid::Duration),
            ("actions", json!(vec![wait; MAX_PARTS]), Invalid::TooLong),
            ("mode", json!({"type": "parallel", "max": 0}), Invalid::Runs),
            ("mode", json!({"type": "queued", "max": 21}), Invalid::Runs),
            ("conditions", json!([deep]), Invalid::TooDeep),
            ("conditions", json!([{"if": "time", "after": "08:00", "before": "08:00"}]), Invalid::EmptyRange),
            ("triggers", json!([{"on": "time", "at": "8h"}]), Invalid::Time),
            ("triggers", json!([{"on": "sun", "event": "sunrise", "offset_min": 361}]), Invalid::Offset),
            (
                "conditions",
                json!([{"if": "state", "device": "a", "test": {"comparison": "above", "capability": "power", "value": true}}]),
                Invalid::NotANumber,
            ),
        ] {
            let mut automation = complete();
            automation[field] = value;
            let refused = read(automation).unwrap_err();
            assert!(refused.contains(&error.to_string()), "{field} : {refused}");
        }
        let mut automation = complete();
        automation["actions"][0]["value"] = 140.into();
        assert!(read(automation).is_err());
    }
}
