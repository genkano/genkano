use serde::{Deserialize, Serialize};

use crate::{CommandId, CommandStatus, DeviceId, State};

/// Un changement dans la maison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Moment du changement, en millisecondes depuis l'époque Unix.
    pub at_ms: u64,
    /// L'appareil concerné.
    pub device: DeviceId,
    /// Ce qui a changé.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// La nature d'un changement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum EventKind {
    /// Une valeur a changé.
    StateChanged(State),
    /// Un bouton a servi. La valeur est l'une des actions de l'appareil.
    ActionTriggered(String),
    /// L'appareil est devenu joignable (`true`) ou muet (`false`).
    AvailabilityChanged(bool),
    /// Une commande a avancé.
    CommandUpdated {
        /// La commande concernée.
        id: CommandId,
        /// Son nouvel avancement.
        status: CommandStatus,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_a_json_round_trip() {
        let kinds = [
            EventKind::StateChanged(State::Power(true)),
            EventKind::ActionTriggered("single".into()),
            EventKind::AvailabilityChanged(false),
            EventKind::CommandUpdated {
                id: CommandId(7),
                status: CommandStatus::Failed { reason: "appareil muet".into() },
            },
        ];
        for kind in kinds {
            let event = Event { at_ms: 1, device: DeviceId::new("lampe").unwrap(), kind };
            let json = serde_json::to_string(&event).unwrap();
            assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), event, "{json}");
        }
    }
}
