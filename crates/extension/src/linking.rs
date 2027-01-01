//! Un compte que l'extension relie elle-même : ce que l'hôte demande à la personne, et
//! chaque étape que l'extension lui montre. L'hôte ne sait rien du service.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::cards::clean;
use crate::form::help_page;
use crate::manifest::InvalidManifest;
use crate::runtime::bindings::genkano::extension::{account, types};
use crate::supervisor::Incoming;

const MAX_FIELDS: usize = 6;
const MAX_ID: usize = 20;
const MAX_LABEL: usize = 40;
const MAX_HINT: usize = 300;
/// Ce qu'une personne écrit.
const MAX_WRITTEN: usize = 500;
/// Le plus long texte qu'un code QR encore lisible à l'écran peut porter.
const MAX_SCAN: usize = 500;
/// Une extension bavarde n'apprend rien de plus à la personne.
const STEPS: usize = 8;

/// Ce que la personne doit écrire avant que l'extension relie son compte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawQuestions")]
pub(crate) struct Questions {
    fields: Vec<Field>,
    /// La page du service qui aide à les remplir.
    #[serde(skip_serializing_if = "Option::is_none")]
    help: Option<String>,
    /// Quoi faire du code QR, si l'extension en montre un.
    #[serde(skip_serializing_if = "Option::is_none")]
    scan: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawQuestions {
    #[serde(default)]
    fields: Vec<Field>,
    #[serde(default)]
    help: Option<String>,
    #[serde(default)]
    scan: Option<String>,
}

/// Un champ à remplir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    id: String,
    label: String,
    /// Où le trouver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    /// Il ne se montre pas pendant qu'il s'écrit.
    #[serde(default)]
    secret: bool,
}

impl TryFrom<RawQuestions> for Questions {
    type Error = InvalidManifest;

    fn try_from(raw: RawQuestions) -> Result<Self, InvalidManifest> {
        let RawQuestions { mut fields, help, scan } = raw;
        let scan = scan.as_deref().map(clean);
        for field in &mut fields {
            field.label = clean(&field.label);
            field.hint = field.hint.as_deref().map(clean);
        }
        let ids: BTreeSet<_> = fields.iter().map(|field| &field.id).collect();
        let short = |text: &String, most| (1..=most).contains(&text.chars().count());
        let good = |Field { id, label, hint, .. }: &Field| {
            (1..=MAX_ID).contains(&id.len())
                && id.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && short(label, MAX_LABEL)
                && hint.as_ref().is_none_or(|hint| short(hint, MAX_HINT))
        };
        let sound = fields.len() <= MAX_FIELDS
            && ids.len() == fields.len()
            && fields.iter().all(good)
            && scan.as_ref().is_none_or(|scan| short(scan, MAX_HINT))
            && help.as_ref().is_none_or(|help| help_page(help));
        if sound { Ok(Self { fields, help, scan }) } else { Err(InvalidManifest::Account) }
    }
}

impl Questions {
    /// Ce que la personne a écrit remplit chaque champ, et rien d'autre.
    pub(crate) fn answered_by(&self, written: &BTreeMap<String, String>) -> bool {
        let filled = |field: &Field| {
            written.get(&field.id).is_some_and(|text| !text.trim().is_empty() && text.len() <= MAX_WRITTEN)
        };
        written.len() == self.fields.len() && self.fields.iter().all(filled)
    }
}

/// Une étape annoncée par l'extension, déjà vérifiée. Elle ne s'écrit jamais dans le
/// journal.
#[derive(Clone, PartialEq, Eq)]
pub enum LinkStep {
    /// Un code QR à montrer, qui porte ce texte.
    Scan(String),
    /// Le compte est relié.
    Done,
    /// Il ne l'est pas, pour cette raison.
    Failed(String),
}

impl From<account::Stage> for LinkStep {
    fn from(step: account::Stage) -> Self {
        let failed = |reason: &str| Self::Failed(reason.into());
        match step {
            account::Stage::Scan(text) if (1..=MAX_SCAN).contains(&text.len()) => Self::Scan(text),
            account::Stage::Scan(_) => failed("L'extension a donné un code impossible à montrer."),
            account::Stage::Done => Self::Done,
            account::Stage::Failed(reason) => match clean(&reason).chars().take(MAX_HINT).collect::<String>() {
                reason if reason.is_empty() => failed("Le service a refusé la connexion. Recommence du début."),
                reason => Self::Failed(reason),
            },
        }
    }
}

/// Une personne attend que l'extension relie son compte.
pub(crate) struct SignIn {
    id: u64,
    fields: BTreeMap<String, String>,
    steps: mpsc::Sender<LinkStep>,
}

/// Demande à une extension de relier son compte.
pub struct Linker(pub(crate) mpsc::Sender<Incoming>);

impl Linker {
    /// Commence. Rend `None` si l'extension est trop occupée.
    pub fn link(self, fields: BTreeMap<String, String>) -> Option<LinkSteps> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let id = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, steps) = mpsc::channel(STEPS);
        self.0.try_send(Incoming::SignIn(SignIn { id, fields, steps: sender })).ok()?;
        Some(LinkSteps { id, steps, events: self.0 })
    }
}

/// Les étapes d'une connexion. Quand cette valeur disparaît, l'extension apprend que
/// personne n'attend plus.
pub struct LinkSteps {
    id: u64,
    steps: mpsc::Receiver<LinkStep>,
    events: mpsc::Sender<Incoming>,
}

impl LinkSteps {
    /// L'étape suivante, ou `None` si l'extension s'est arrêtée. Peut être abandonné sans
    /// rien perdre.
    pub async fn next(&mut self) -> Option<LinkStep> {
        self.steps.recv().await
    }
}

impl Drop for LinkSteps {
    fn drop(&mut self) {
        let _ = self.events.try_send(Incoming::SignInStopped(self.id));
    }
}

/// Les connexions que l'extension n'a pas encore finies.
#[derive(Default)]
pub(crate) struct SignIns(BTreeMap<u64, mpsc::Sender<LinkStep>>);

impl SignIns {
    pub(crate) fn open(&mut self, SignIn { id, fields, steps }: SignIn) -> types::SignIn {
        self.0.retain(|_, steps| !steps.is_closed());
        self.0.insert(id, steps);
        types::SignIn { id, fields: fields.into_iter().map(|(id, value)| types::Entry { id, value }).collect() }
    }

    /// Rend vrai si l'extension doit l'apprendre.
    pub(crate) fn stop(&mut self, id: u64) -> bool {
        self.0.remove(&id).is_some()
    }

    pub(crate) fn step(&mut self, id: u64, step: LinkStep) {
        let Some(steps) = self.0.get(&id) else { return };
        // La personne a pu partir entre-temps.
        let _ = steps.try_send(step.clone());
        if !matches!(step, LinkStep::Scan(_)) {
            self.0.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn questions_are_checked() {
        let read = |value: Value| serde_json::from_value::<Questions>(value);
        let good = json!({"fields": [{"id": "user_code", "label": " Code ", "hint": "Dans\nl'application"}],
            "help": "https://example.com/aide#code", "scan": "Balaie ce code."});
        let questions = read(good.clone()).unwrap();
        assert_eq!(questions.fields[0].label, "Code");
        let written = |all: &[(&str, &str)]| all.iter().map(|&(id, text)| (id.into(), text.into())).collect();
        assert!(questions.answered_by(&written(&[("user_code", "abc")])));
        for wrong in [&[][..], &[("user_code", " ")], &[("autre", "abc")], &[("user_code", "abc"), ("b", "c")]] {
            assert!(!questions.answered_by(&written(wrong)), "{wrong:?}");
        }
        assert!(read(json!({})).unwrap().answered_by(&BTreeMap::new()));
        for (name, wrong) in [
            ("fields", json!([{"id": "A", "label": "Code"}])),
            ("fields", json!([{"id": "a", "label": ""}])),
            ("fields", json!([{"id": "a", "label": "A"}, {"id": "a", "label": "B"}])),
            ("help", json!("http://example.com")),
            ("scan", json!("")),
            ("inconnu", json!(1)),
        ] {
            let mut written = good.clone();
            written[name] = wrong;
            assert!(read(written).is_err(), "{name}");
        }
    }

    #[tokio::test]
    async fn steps_reach_the_person_until_the_last() {
        let (events, mut received) = mpsc::channel(4);
        let fields = BTreeMap::from([("a".to_owned(), "b".to_owned())]);
        let mut steps = Linker(events).link(fields).unwrap();
        let Some(Incoming::SignIn(asked)) = received.recv().await else { panic!() };
        let mut all = SignIns::default();
        let told = all.open(asked);
        assert_eq!((&*told.fields[0].id, &*told.fields[0].value), ("a", "b"));
        all.step(told.id + 1, LinkStep::Failed("autre".into()));
        all.step(told.id, LinkStep::Scan("texte".into()));
        assert!(matches!(steps.next().await, Some(LinkStep::Scan(text)) if text == "texte"));
        all.step(told.id, LinkStep::Done);
        all.step(told.id, LinkStep::Failed("trop tard".into()));
        assert!(matches!(steps.next().await, Some(LinkStep::Done)));
        assert!(steps.next().await.is_none());
        drop(steps);
        assert!(matches!(received.recv().await, Some(Incoming::SignInStopped(id)) if id == told.id));
        // La connexion est finie : l'extension n'a rien à apprendre.
        assert!(!all.stop(told.id));
    }

    #[test]
    fn a_step_is_shown_safely() {
        let step = |step| LinkStep::from(step);
        assert!(step(account::Stage::Scan("a".repeat(501))) == step(account::Stage::Scan(String::new())));
        assert!(step(account::Stage::Done) == LinkStep::Done);
        assert!(matches!(step(account::Stage::Failed("\n".into())), LinkStep::Failed(reason) if reason.len() > 10));
    }
}
