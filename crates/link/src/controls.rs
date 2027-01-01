//! Les réglages qu'une extension décrit elle-même. Genkano les montre et suit leurs
//! changements sans savoir ce qu'ils font.

use std::collections::{BTreeMap, BTreeSet};

use genkano_model::{CommandId, CommandStatus, DeviceId, Event, EventKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub(crate) const MAX_ID: usize = 60;
pub(crate) const MAX_NAME: usize = 60;
const MAX_TEXT: usize = 200;
const MAX_UNIT: usize = 12;
const MAX_CHOICES: usize = 50;
/// Au-delà, les gestes d'une ligne ne tiennent plus sur un téléphone.
const MAX_ACTIONS: usize = 4;
const MAX_DECIMALS: u8 = 3;
/// Au-delà, un nombre ne se règle plus avec une barre.
const MAX_STEPS: i64 = 10_000;
/// Délai de confirmation habituel, et le plus long qu'une extension peut demander.
const CONFIRM_S: u32 = 10;
const LONGEST_S: u32 = 600;

/// La valeur d'un réglage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Reading {
    /// Un interrupteur allumé ou éteint.
    On(bool),
    /// Sans virgule : 215 vaut 21,5 avec une décimale.
    Number(i32),
    /// Un texte, ou l'identifiant d'un choix.
    Text(String),
}

/// Ce que la personne peut en faire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    /// Allumer ou éteindre.
    Switch,
    /// Choisir parmi plusieurs valeurs.
    Choice {
        /// Dans l'ordre où les montrer.
        options: Vec<Choice>,
    },
    /// Choisir un nombre.
    Number(Range),
    /// Lancer quelque chose.
    Button,
    /// Une information, sans rien à changer.
    Text,
    /// Un texte à écrire, comme un nom.
    Entry {
        /// Le nombre de caractères permis.
        longest: u16,
    },
    /// Un élément d'une liste et ce qu'on peut en faire. Sa valeur le décrit.
    Actions {
        /// Dans l'ordre où les montrer.
        options: Vec<Choice>,
    },
}

/// Un des choix possibles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// Ce que l'extension reçoit.
    pub value: String,
    /// Ce que la personne lit.
    pub label: String,
    /// Ce qui va se passer, à accepter avant. Seulement pour un geste.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

impl Choice {
    fn is_valid(&self) -> bool {
        is_text(&self.value, MAX_ID)
            && is_text(&self.label, MAX_NAME)
            && self.confirm.as_ref().is_none_or(|text| is_text(text, MAX_TEXT))
    }
}

/// Des choix tous différents, et bien écrits.
fn are_choices(options: &[Choice], most: usize) -> bool {
    let values: BTreeSet<_> = options.iter().map(|option| &option.value).collect();
    (1..=most).contains(&options.len()) && values.len() == options.len() && options.iter().all(Choice::is_valid)
}

/// Les nombres possibles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Range {
    /// Le plus petit.
    pub min: i32,
    /// Le plus grand, un nombre entier de pas après `min`.
    pub max: i32,
    /// L'écart entre deux nombres.
    pub step: u32,
    /// Les chiffres après la virgule.
    pub decimals: u8,
    /// Écrite après le nombre.
    pub unit: Option<String>,
}

impl Shape {
    fn is_valid(&self) -> bool {
        match self {
            Self::Switch | Self::Button | Self::Text => true,
            Self::Choice { options } => {
                are_choices(options, MAX_CHOICES) && options.iter().all(|option| option.confirm.is_none())
            }
            Self::Actions { options } => are_choices(options, MAX_ACTIONS),
            Self::Entry { longest } => (1..=MAX_TEXT).contains(&usize::from(*longest)),
            Self::Number(Range { min, max, step, decimals, unit }) => {
                let span = i64::from(*max) - i64::from(*min);
                let step = i64::from(*step);
                span > 0
                    && step > 0
                    && span % step == 0
                    && span / step <= MAX_STEPS
                    && *decimals <= MAX_DECIMALS
                    && unit.as_ref().is_none_or(|unit| is_text(unit, MAX_UNIT))
            }
        }
    }

    /// L'appareil peut annoncer cette valeur.
    fn reads(&self, value: &Reading) -> bool {
        match (self, value) {
            (Self::Switch, Reading::On(_)) => true,
            (Self::Choice { options }, Reading::Text(chosen)) => options.iter().any(|option| option.value == *chosen),
            (Self::Number(Range { min, max, .. }), Reading::Number(number)) => (min..=max).contains(&number),
            (Self::Text | Self::Actions { .. }, Reading::Text(text)) => text.chars().count() <= MAX_TEXT,
            (Self::Entry { longest }, Reading::Text(text)) => {
                text.chars().count() <= usize::from(*longest) && !text.contains(char::is_control)
            }
            _ => false,
        }
    }

    /// Une personne peut demander cette valeur. Un bouton n'en a pas.
    fn takes(&self, value: Option<&Reading>) -> bool {
        match (self, value) {
            (Self::Button, None) => true,
            (Self::Text | Self::Button, _) | (_, None) => false,
            (Self::Actions { options }, Some(Reading::Text(chosen))) => {
                options.iter().any(|option| option.value == *chosen)
            }
            (Self::Number(Range { min, step, .. }), Some(Reading::Number(number))) => {
                self.reads(&Reading::Number(*number)) && (i64::from(*number) - i64::from(*min)) % i64::from(*step) == 0
            }
            (_, Some(value)) => self.reads(value),
        }
    }
}

/// Un réglage d'un appareil et sa valeur connue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Control {
    id: String,
    name: String,
    /// L'onglet où le montrer. Sans lui, il reste avec les commandes de l'appareil.
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    #[serde(flatten)]
    shape: Shape,
    /// Ce qui va se passer, à accepter avant.
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm: Option<String>,
    value: Option<Reading>,
}

/// Le réglage est mal décrit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("un réglage est mal décrit")]
pub struct InvalidControl;

/// Le réglage ne peut pas prendre cette valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Unsettable {
    #[error("cet appareil n'a pas ce réglage")]
    /// L'appareil ou le réglage manque.
    Unknown,
    #[error("ce réglage n'accepte pas cette valeur")]
    /// La valeur est hors des bornes ou des choix.
    Value,
}

impl Control {
    /// Vérifie la description. La valeur n'est pas encore connue.
    pub fn new(id: String, name: String, shape: Shape, confirm: Option<String>) -> Result<Self, InvalidControl> {
        let written = is_text(&id, MAX_ID)
            && is_text(&name, MAX_NAME)
            && confirm.as_ref().is_none_or(|text| is_text(text, MAX_TEXT));
        if written && shape.is_valid() {
            Ok(Self { id, name, group: None, shape, confirm, value: None })
        } else {
            Err(InvalidControl)
        }
    }

    /// Range le réglage dans un onglet.
    pub fn grouped(self, group: Option<String>) -> Result<Self, InvalidControl> {
        if group.as_ref().is_none_or(|group| is_text(group, MAX_NAME)) {
            Ok(Self { group, ..self })
        } else {
            Err(InvalidControl)
        }
    }

    /// Son identifiant dans l'appareil.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Reprend la valeur d'avant, si elle a encore un sens.
    pub fn inherit(&mut self, before: &Self) {
        self.value = before.value.clone().filter(|value| self.shape.reads(value));
    }

    /// Note ce que l'appareil annonce. Rend vrai si la valeur change.
    pub fn report(&mut self, value: Option<Reading>) -> bool {
        if value.as_ref().is_some_and(|value| !self.shape.reads(value)) || self.value == value {
            return false;
        }
        self.value = value;
        true
    }
}

pub(crate) fn is_text(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most && !text.contains(char::is_control)
}

/// Les réglages de chaque appareil.
pub type Panels = BTreeMap<DeviceId, Vec<Control>>;

/// Vérifie qu'un réglage existe et accepte cette valeur.
pub fn settable(panels: &Panels, device: &DeviceId, control: &str, value: Option<&Reading>) -> Result<(), Unsettable> {
    let known = panels.get(device).and_then(|controls| controls.iter().find(|known| known.id == control));
    if known.ok_or(Unsettable::Unknown)?.shape.takes(value) { Ok(()) } else { Err(Unsettable::Value) }
}

/// Suit les changements de réglages jusqu'à leur confirmation ou leur échec, comme
/// [`Commands`](crate::Commands) pour les commandes.
#[derive(Debug, Default)]
pub struct Adjustments(BTreeMap<CommandId, Adjustment>);

#[derive(Debug)]
struct Adjustment {
    device: DeviceId,
    control: String,
    /// Les valeurs qui confirment, une fois la demande envoyée.
    expected: Option<Vec<Reading>>,
    deadline_ms: u64,
}

impl Adjustment {
    fn told(&self, id: CommandId, status: CommandStatus, at_ms: u64) -> Event {
        Event { at_ms, device: self.device.clone(), kind: EventKind::CommandUpdated { id, status } }
    }
}

impl Adjustments {
    /// Aucun changement n'attend.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Une personne demande un changement. L'extension a jusqu'à `deadline_ms` pour l'envoyer.
    pub fn request(
        &mut self,
        id: CommandId,
        device: DeviceId,
        control: String,
        deadline_ms: u64,
        now_ms: u64,
    ) -> Event {
        let asked = Adjustment { device, control, expected: None, deadline_ms };
        let event = asked.told(id, CommandStatus::Requested, now_ms);
        self.0.insert(id, asked);
        event
    }

    /// Le changement est parti. Une des valeurs de `expected` le confirme. Sans aucune,
    /// l'appareil l'a déjà accepté.
    pub fn sent(&mut self, id: CommandId, expected: Vec<Reading>, within_s: Option<u32>, now_ms: u64) -> Vec<Event> {
        let Some(asked) = self.0.get_mut(&id).filter(|asked| asked.expected.is_none()) else { return Vec::new() };
        let delay = within_s.unwrap_or(CONFIRM_S).clamp(1, LONGEST_S);
        asked.deadline_ms = now_ms.saturating_add(u64::from(delay) * 1000);
        let sent = asked.told(id, CommandStatus::Sent, now_ms);
        let (device, control) = (asked.device.clone(), asked.control.clone());
        let accepted = expected.is_empty();
        asked.expected = Some(expected);

        // Seul le plus récent changement d'un même réglage compte encore.
        let older = |other: &CommandId, asked: &mut Adjustment| {
            *other < id && asked.expected.is_some() && asked.device == device && asked.control == control
        };
        let old: Vec<_> = self.0.extract_if(.., older).collect();
        let mut events = failed(old, "une commande plus récente l'a remplacée", now_ms);
        events.push(sent);
        if accepted {
            events.extend(self.0.remove(&id).map(|asked| asked.told(id, CommandStatus::Confirmed, now_ms)));
        }
        events
    }

    /// L'appareil annonce une valeur, même déjà connue.
    pub fn reported(&mut self, device: &DeviceId, control: &str, value: &Reading, now_ms: u64) -> Vec<Event> {
        let awaited = |_: &CommandId, asked: &mut Adjustment| {
            asked.device == *device
                && asked.control == control
                && asked.expected.as_ref().is_some_and(|expected| expected.contains(value))
        };
        let done = self.0.extract_if(.., awaited);
        done.map(|(id, asked)| asked.told(id, CommandStatus::Confirmed, now_ms)).collect()
    }

    /// Fait échouer un changement, s'il attend encore.
    pub fn fail(&mut self, id: CommandId, reason: &str, now_ms: u64) -> Vec<Event> {
        failed(self.0.remove_entry(&id).into_iter().collect(), reason, now_ms)
    }

    /// Fait échouer ceux qui attendent depuis trop longtemps.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Event> {
        let (unsent, unconfirmed): (Vec<_>, Vec<_>) = self
            .0
            .extract_if(.., |_, asked| asked.deadline_ms <= now_ms)
            .partition(|(_, asked)| asked.expected.is_none());
        let mut events = failed(unsent, "l'extension n'a pas envoyé la commande", now_ms);
        events.extend(failed(unconfirmed, "l'appareil n'a pas confirmé la commande", now_ms));
        events
    }

    /// Fait échouer tout ce qui attend.
    pub fn abandon(&mut self, reason: &str, now_ms: u64) -> Vec<Event> {
        failed(std::mem::take(&mut self.0).into_iter().collect(), reason, now_ms)
    }
}

fn failed(asked: Vec<(CommandId, Adjustment)>, reason: &str, now_ms: u64) -> Vec<Event> {
    let status = CommandStatus::Failed { reason: reason.into() };
    asked.into_iter().map(|(id, asked)| asked.told(id, status.clone(), now_ms)).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn control(shape: Shape) -> Result<Control, InvalidControl> {
        Control::new("a".into(), "Puissance".into(), shape, None)
    }

    fn range(min: i32, max: i32, step: u32) -> Shape {
        Shape::Number(Range { min, max, step, decimals: 1, unit: Some("°C".into()) })
    }

    fn choice(values: &[&str]) -> Shape {
        Shape::Choice { options: values.iter().map(|value| option(value, None)).collect() }
    }

    fn option(value: &str, confirm: Option<&str>) -> Choice {
        Choice { value: value.into(), label: "Nom".into(), confirm: confirm.map(Into::into) }
    }

    fn text(value: &str) -> Reading {
        Reading::Text(value.into())
    }

    #[test]
    fn a_badly_described_control_is_refused() {
        for right in [Shape::Switch, Shape::Button, Shape::Text, range(-50, 100, 5), choice(&["a", "b"])] {
            assert!(control(right).is_ok());
        }
        let many: Vec<_> = (0..=MAX_CHOICES).map(|n| n.to_string()).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        let wrong = [
            range(10, 10, 1),
            range(0, 10, 0),
            range(0, 10, 3),
            range(i32::MIN, i32::MAX, 1),
            choice(&[]),
            choice(&["a", "a"]),
            choice(&[" "]),
            choice(&many),
        ];
        for wrong in wrong {
            assert!(control(wrong.clone()).is_err(), "{wrong:?}");
        }
        assert!(Control::new("a".into(), "b".repeat(MAX_NAME + 1), Shape::Switch, None).is_err());
        assert!(Control::new("a".into(), "b\n".into(), Shape::Switch, None).is_err());
        assert!(Control::new("a".into(), "b".into(), Shape::Switch, Some(String::new())).is_err());
    }

    #[test]
    fn only_possible_values_are_taken_or_read() {
        let device = DeviceId::new("x:1").unwrap();
        let takes = |shape: Shape, value: Option<Reading>| {
            let panels = Panels::from([(device.clone(), vec![control(shape).unwrap()])]);
            settable(&panels, &device, "a", value.as_ref())
        };
        assert_eq!(takes(Shape::Switch, Some(Reading::On(true))), Ok(()));
        assert_eq!(takes(range(-50, 100, 5), Some(Reading::Number(-45))), Ok(()));
        assert_eq!(takes(choice(&["a"]), Some(text("a"))), Ok(()));
        assert_eq!(takes(Shape::Button, None), Ok(()));
        for (shape, value) in [
            (Shape::Switch, None),
            (Shape::Switch, Some(Reading::Number(1))),
            (range(-50, 100, 5), Some(Reading::Number(-44))),
            (range(-50, 100, 5), Some(Reading::Number(105))),
            (choice(&["a"]), Some(text("b"))),
            (Shape::Button, Some(Reading::On(true))),
            (Shape::Text, Some(text("a"))),
        ] {
            assert_eq!(takes(shape, value), Err(Unsettable::Value));
        }
        assert_eq!(settable(&Panels::new(), &device, "a", None), Err(Unsettable::Unknown));

        // Un appareil peut annoncer une valeur entre deux pas, jamais hors des bornes.
        let mut number = control(range(0, 100, 10)).unwrap();
        assert!(number.report(Some(Reading::Number(33))));
        assert!(!number.report(Some(Reading::Number(33))));
        assert!(!number.report(Some(Reading::Number(101))));
        let mut narrower = control(range(0, 30, 10)).unwrap();
        narrower.inherit(&number);
        assert_eq!(narrower.value, None);
    }

    #[test]
    fn an_item_has_its_own_gestures_and_a_name_is_short() {
        let item = |options: Vec<Choice>| Shape::Actions { options };
        let gestures = || vec![option("start", None), option("remove", Some("La recette sera effacée."))];
        let mut row = control(item(gestures())).unwrap().grouped(Some("Recettes".into())).unwrap();
        assert!(row.report(Some(text("Un Flat White, puis un ristretto"))));
        assert!(row.shape.takes(Some(&text("remove"))));
        assert!(!row.shape.takes(Some(&text("Un Flat White, puis un ristretto"))));
        assert!(!row.shape.takes(None));
        let wanted = json!({
            "id": "a", "name": "Puissance", "group": "Recettes", "kind": "actions",
            "options": [
                {"value": "start", "label": "Nom"},
                {"value": "remove", "label": "Nom", "confirm": "La recette sera effacée."}
            ],
            "value": "Un Flat White, puis un ristretto"
        });
        assert_eq!(serde_json::to_value(row).unwrap(), wanted);
        assert!(control(Shape::Choice { options: gestures() }).is_err());
        assert!(control(item((0..5).map(|n| option(&n.to_string(), None)).collect())).is_err());
        assert!(control(Shape::Button).unwrap().grouped(Some(" ".into())).is_err());

        let name = Shape::Entry { longest: 5 };
        assert!(name.takes(Some(&text("Zoé é"))) && name.takes(Some(&text(""))));
        assert!(!name.takes(Some(&text("Camille"))) && !name.takes(Some(&text("a\n"))) && !name.takes(None));
        assert!(control(Shape::Entry { longest: 0 }).is_err());
    }

    #[test]
    fn the_interface_reads_a_control() {
        let mut number = control(range(0, 100, 5)).unwrap();
        number.report(Some(Reading::Number(15)));
        let wanted = json!({
            "id": "a", "name": "Puissance", "kind": "number",
            "min": 0, "max": 100, "step": 5, "decimals": 1, "unit": "°C", "value": 15
        });
        assert_eq!(serde_json::to_value(number).unwrap(), wanted);
        let read = |value| serde_json::from_value::<Reading>(value).ok();
        assert_eq!(read(json!(true)), Some(Reading::On(true)));
        assert_eq!(read(json!("fort")), Some(text("fort")));
        assert_eq!(read(json!(3_000_000_000_i64)), None);
    }

    fn statuses(events: Vec<Event>) -> Vec<(u64, &'static str)> {
        let name = |event: Event| match event.kind {
            EventKind::CommandUpdated { id, status } => {
                let status = match status {
                    CommandStatus::Requested => "demandée",
                    CommandStatus::Sent => "envoyée",
                    CommandStatus::Confirmed => "confirmée",
                    CommandStatus::Failed { .. } => "échouée",
                };
                Some((id.0, status))
            }
            _ => None,
        };
        events.into_iter().filter_map(name).collect()
    }

    #[test]
    fn a_change_is_followed_until_one_of_its_values() {
        let device = DeviceId::new("x:1").unwrap();
        let mut all = Adjustments::default();
        let ask = |all: &mut Adjustments, id, control: &str| {
            statuses(vec![all.request(CommandId(id), device.clone(), control.into(), 100, 0)])
        };
        assert_eq!(ask(&mut all, 1, "a"), [(1, "demandée")]);
        // Une valeur arrivée avant l'envoi ne confirme rien.
        assert!(all.reported(&device, "a", &text("parti"), 1).is_empty());
        let values = vec![text("parti"), text("en route")];
        assert_eq!(statuses(all.sent(CommandId(1), values.clone(), Some(60), 1)), [(1, "envoyée")]);
        assert!(all.sent(CommandId(1), Vec::new(), None, 1).is_empty());
        assert!(all.reported(&device, "b", &text("parti"), 2).is_empty());
        assert!(all.expire(60_000).is_empty());
        assert_eq!(statuses(all.reported(&device, "a", &text("en route"), 2)), [(1, "confirmée")]);

        // Sans valeur à attendre, l'envoi suffit.
        ask(&mut all, 2, "bouton");
        assert_eq!(statuses(all.sent(CommandId(2), Vec::new(), None, 1)), [(2, "envoyée"), (2, "confirmée")]);

        // Le plus récent remplace celui qui attend sur le même réglage.
        for (id, control) in [(3, "a"), (4, "a"), (5, "b")] {
            ask(&mut all, id, control);
        }
        all.sent(CommandId(3), values.clone(), None, 1);
        assert_eq!(statuses(all.sent(CommandId(4), values, Some(9999), 1)), [(3, "échouée"), (4, "envoyée")]);
        // Le délai demandé a une limite, et l'extension a le sien.
        assert_eq!(statuses(all.expire(100)), [(5, "échouée")]);
        assert_eq!(statuses(all.expire(600_001)), [(4, "échouée")]);
        assert!(all.is_empty());

        ask(&mut all, 6, "a");
        assert_eq!(statuses(all.fail(CommandId(6), "non", 1)), [(6, "échouée")]);
        ask(&mut all, 7, "a");
        assert_eq!(statuses(all.abandon("arrêtée", 1)), [(7, "échouée")]);
        assert!(all.fail(CommandId(7), "non", 1).is_empty());
    }
}
