//! Ce qui reste à faire après un redémarrage.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::Now;

/// Temps laissé aux appareils pour donner leurs valeurs, une fois revenus.
const SETTLE_MS: u64 = 10_000;
/// Au-delà, on reprend sans les appareils qui manquent encore.
const GIVE_UP_MS: u64 = 5 * 60_000;
/// Une attente finie depuis plus longtemps n'a plus de sens.
const STALE: SignedDuration = SignedDuration::from_hours(24);

/// Une attente, qui survit à un redémarrage.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Alarm {
    /// Le moment du réveil, dans l'unité de [`Now::ms`].
    pub at: u64,
    /// Le même moment sur l'horloge, le seul qui ait un sens après un redémarrage.
    pub until: Timestamp,
    /// Le réveil voulu, tant que les appareils ne sont pas revenus.
    held: Option<u64>,
}

impl Alarm {
    pub fn new(now: Now, delay_ms: u64) -> Self {
        let delay = SignedDuration::from_millis(i64::try_from(delay_ms).unwrap_or(i64::MAX));
        Self { at: now.ms + delay_ms, until: now.wall.checked_add(delay).unwrap_or(now.wall), held: None }
    }

    /// Reprend une attente qui durait `delay_ms`, ou `None` si elle est trop ancienne.
    pub fn restored(until: Timestamp, delay_ms: u64, now: Now) -> Option<Self> {
        let left = until.duration_since(now.wall);
        if left < -STALE {
            return None;
        }
        // Une horloge en retard au démarrage n'allonge pas l'attente.
        let left = u64::try_from(left.as_millis().max(0)).unwrap_or(u64::MAX).min(delay_ms);
        let resumed = Self::new(now, left);
        Some(Self { at: resumed.at.max(now.ms + GIVE_UP_MS), held: Some(resumed.at), ..resumed })
    }

    /// Les appareils sont revenus.
    pub fn release(&mut self, now: Now) {
        if let Some(wanted) = self.held.take() {
            self.at = wanted.max(now.ms + SETTLE_MS);
        }
    }

    /// L'horloge a sauté : la durée restante ne change pas.
    pub fn shift(&mut self, jump: SignedDuration) {
        self.until = self.until.checked_add(jump).unwrap_or(self.until);
    }
}

/// Une attente enregistrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Paused {
    /// L'étape suivante d'une exécution, ou le numéro d'un déclencheur.
    pub index: usize,
    pub until: Timestamp,
}

/// Ce qu'une automatisation a en cours. À relire avec la même définition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub(crate) runs: Vec<Paused>,
    /// Les déclencheurs dont le test est vrai depuis moins longtemps que voulu.
    pub(crate) held: Vec<Paused>,
    pub(crate) waiting: usize,
}
