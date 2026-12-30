//! Ce qu'une automatisation a fait, ou pourquoi elle n'a rien fait.

use std::collections::VecDeque;

use jiff::Timestamp;
use rusty_home_model::{DeviceId, State};
use serde::{Deserialize, Serialize};

/// Traces gardées par automatisation, d'un côté celles qui ont agi, de l'autre
/// celles qui n'ont rien fait : les secondes, nombreuses, ne chassent pas les
/// premières.
const KEPT: usize = 20;

/// Le résultat d'une condition au moment du contrôle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// `None` si une valeur nécessaire était inconnue.
    pub held: Option<bool>,
    /// La valeur trouvée, pour l'état d'un appareil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<State>,
}

/// Où en est un déclenchement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Les conditions n'étaient pas vraies.
    Blocked,
    /// L'automatisation était déjà en cours.
    Busy,
    /// Elle s'était lancée trop souvent.
    TooOften,
    /// Elle attend la fin d'une autre exécution.
    Queued,
    /// Elle est en cours.
    Running,
    /// Elle est allée au bout.
    Finished,
    /// Un nouveau lancement ou une modification l'a arrêtée.
    Interrupted,
}

impl Outcome {
    fn acted(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Finished | Self::Interrupted)
    }

    fn ongoing(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// Un ordre resté sans effet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// L'appareil visé, ou `None` si une scène manque.
    pub device: Option<DeviceId>,
    /// L'explication à montrer.
    pub reason: String,
}

/// Une action faite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {
    /// Son numéro : les actions se comptent dans l'ordre d'écriture, un « si »
    /// avant son contenu.
    pub action: usize,
    /// L'heure, en millisecondes depuis 1970.
    pub at_ms: i64,
    /// La fin prévue d'une attente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
    /// Pour un « si », ses conditions comme dans [`Trace::conditions`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Verdict>,
    /// Les ordres sans effet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Problem>,
}

/// L'histoire d'un déclenchement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    /// Augmente à chaque déclenchement.
    pub id: u64,
    /// L'heure, en millisecondes depuis 1970.
    pub at_ms: i64,
    /// Le numéro du déclencheur, ou `None` pour une reprise après un redémarrage.
    pub trigger: Option<usize>,
    /// Le résultat de chaque condition, dans l'ordre d'écriture, un groupe avant
    /// son contenu.
    pub conditions: Vec<Verdict>,
    /// La suite donnée.
    pub outcome: Outcome,
    /// Les actions faites, dans l'ordre.
    pub steps: Vec<Done>,
}

/// L'action qui a donné un ordre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub(crate) trace: u64,
    pub(crate) action: usize,
}

#[derive(Default)]
pub(crate) struct Traces {
    list: VecDeque<Trace>,
    next: u64,
}

impl Traces {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Trace> {
        self.list.iter()
    }

    pub fn add(&mut self, at: Timestamp, trigger: Option<usize>, conditions: Vec<Verdict>, outcome: Outcome) -> u64 {
        let id = self.next;
        self.next += 1;
        self.list.push_back(Trace { id, at_ms: at.as_millisecond(), trigger, conditions, outcome, steps: Vec::new() });
        let same = |trace: &Trace| trace.outcome.acted() == outcome.acted();
        if self.list.iter().filter(|trace| same(trace)).count() > KEPT
            && let Some(old) = self.list.iter().position(|trace| same(trace) && !trace.outcome.ongoing())
        {
            self.list.remove(old);
        }
        id
    }

    fn find(&mut self, id: u64) -> Option<&mut Trace> {
        self.list.iter_mut().rev().find(|trace| trace.id == id)
    }

    pub fn end(&mut self, id: u64, outcome: Outcome) {
        if let Some(trace) = self.find(id) {
            trace.outcome = outcome;
        }
    }

    pub fn forget(&mut self, id: u64) {
        self.list.retain(|trace| trace.id != id);
    }

    /// La plus ancienne qui attend son tour.
    pub fn queued(&self) -> Option<u64> {
        self.list.iter().find(|trace| trace.outcome == Outcome::Queued).map(|trace| trace.id)
    }

    /// Plus rien n'est en cours.
    pub fn interrupt(&mut self) {
        for trace in self.list.iter_mut().filter(|trace| trace.outcome.ongoing()) {
            trace.outcome = Outcome::Interrupted;
        }
    }

    pub fn step(&mut self, id: u64, done: Done) {
        if let Some(trace) = self.find(id) {
            trace.steps.push(done);
        }
    }

    pub fn problem(&mut self, Origin { trace, action }: Origin, problem: Problem) {
        let done = self.find(trace).and_then(|trace| trace.steps.iter_mut().rev().find(|done| done.action == action));
        if let Some(done) = done {
            done.problems.push(problem);
        }
    }
}
