use std::collections::BTreeSet;
use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Capability, Celsius, Command, DeviceId, HeatingMode, Position, RoomId, UnsupportedCapability};

/// La place d'un appareil sur le plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// La pièce de l'appareil.
    pub room: RoomId,
    /// Sa position sur l'étage de cette pièce.
    pub position: Position,
}

/// La consigne la plus basse dépasse la plus haute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("la consigne la plus basse doit être sous la plus haute")]
pub struct InvalidThermostat;

/// Ce qu'un chauffage accepte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawThermostat")]
pub struct Thermostat {
    min: Celsius,
    max: Celsius,
    step: NonZeroU16,
    modes: BTreeSet<HeatingMode>,
}

#[derive(Deserialize)]
struct RawThermostat {
    min: Celsius,
    max: Celsius,
    step: NonZeroU16,
    modes: BTreeSet<HeatingMode>,
}

impl TryFrom<RawThermostat> for Thermostat {
    type Error = InvalidThermostat;

    fn try_from(RawThermostat { min, max, step, modes }: RawThermostat) -> Result<Self, InvalidThermostat> {
        Self::new(min, max, step, modes)
    }
}

impl Thermostat {
    /// Décrit un chauffage. `step` est l'écart entre deux consignes, en
    /// dixièmes de degré. Sans choix de mode, `modes` est vide.
    pub fn new(
        min: Celsius,
        max: Celsius,
        step: NonZeroU16,
        modes: BTreeSet<HeatingMode>,
    ) -> Result<Self, InvalidThermostat> {
        if min < max { Ok(Self { min, max, step, modes }) } else { Err(InvalidThermostat) }
    }

    /// La consigne la plus basse, puis la plus haute.
    pub fn range(&self) -> (Celsius, Celsius) {
        (self.min, self.max)
    }

    /// L'écart entre deux consignes, en dixièmes de degré.
    pub fn step(&self) -> NonZeroU16 {
        self.step
    }

    /// Les modes acceptés.
    pub fn modes(&self) -> &BTreeSet<HeatingMode> {
        &self.modes
    }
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
    /// Les limites de son chauffage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermostat: Option<Thermostat>,
    /// Ce que ses boutons peuvent annoncer, par exemple `single` ou `hold`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub actions: BTreeSet<String>,
}

impl Device {
    /// Vérifie que l'appareil sait exécuter la commande.
    pub fn accepts(&self, command: Command) -> Result<(), UnsupportedCapability> {
        let capability = command.target_state().capability();
        let known_mode = match (command, &self.thermostat) {
            (Command::SetHeatingMode(mode), Some(thermostat)) => thermostat.modes.contains(&mode),
            (Command::SetHeatingMode(_), None) => false,
            _ => true,
        };
        if known_mode && self.capabilities.contains(&capability) {
            Ok(())
        } else {
            Err(UnsupportedCapability(capability))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thermostat_is_checked_in_json_too() {
        let read = |json| serde_json::from_str::<Thermostat>(json);
        assert!(read(r#"{"min":40,"max":350,"step":5,"modes":["off","heat"]}"#).is_ok());
        assert!(read(r#"{"min":350,"max":40,"step":5,"modes":[]}"#).is_err());
        assert!(read(r#"{"min":40,"max":350,"step":0,"modes":[]}"#).is_err());
    }

    #[test]
    fn only_the_known_heating_modes_are_accepted() {
        let modes = BTreeSet::from([HeatingMode::Off, HeatingMode::Heat]);
        let step = NonZeroU16::new(5).unwrap();
        let radiator = Device {
            id: DeviceId::new("radiateur").unwrap(),
            name: "Radiateur".into(),
            placement: None,
            capabilities: BTreeSet::from([Capability::HeatingMode]),
            thermostat: Some(Thermostat::new(Celsius::MIN, Celsius::MAX, step, modes).unwrap()),
            actions: BTreeSet::new(),
        };
        assert!(radiator.accepts(Command::SetHeatingMode(HeatingMode::Off)).is_ok());
        assert!(radiator.accepts(Command::SetHeatingMode(HeatingMode::Auto)).is_err());
    }
}
