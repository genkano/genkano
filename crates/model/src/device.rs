use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Capability, Command, DeviceId, Position, RoomId, UnsupportedCapability};

/// La place d'un appareil sur le plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// La pièce de l'appareil.
    pub room: RoomId,
    /// Sa position sur l'étage de cette pièce.
    pub position: Position,
}

/// Un appareil de la maison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// Identifiant de l'appareil.
    pub id: DeviceId,
    /// Nom affiché.
    pub name: String,
    /// Sa place, ou `None` tant qu'il n'est pas posé sur le plan.
    pub placement: Option<Placement>,
    /// Ce qu'il sait faire et mesurer.
    pub capabilities: BTreeSet<Capability>,
}

impl Device {
    /// Vérifie que l'appareil sait exécuter la commande.
    pub fn accepts(&self, command: Command) -> Result<(), UnsupportedCapability> {
        let capability = command.target_state().capability();
        if self.capabilities.contains(&capability) { Ok(()) } else { Err(UnsupportedCapability(capability)) }
    }
}
