use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Celsius, Color, CommandId, DeviceId, HeatingMode, Mired, Percent, State, Vacuum};

/// Un ordre pour un aspirateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VacuumOrder {
    /// Commence le ménage, ou le reprend après une pause.
    Clean,
    /// S'arrête sur place.
    Pause,
    /// Rentre à sa base.
    Dock,
}

/// Un ordre pour un appareil. Un capteur n'a aucune commande.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", content = "value", rename_all = "snake_case")]
pub enum Command {
    /// Allume ou éteint.
    SetPower(bool),
    /// Règle la luminosité.
    SetBrightness(Percent),
    /// Règle la température de couleur.
    SetColorTemperature(Mired),
    /// Règle la couleur, sans toucher à la luminosité.
    SetColor(Color),
    /// Règle l'ouverture d'un volet : 0 est fermé, 100 est ouvert.
    SetCoverPosition(Percent),
    /// Règle la consigne de chauffage.
    SetTargetTemperature(Celsius),
    /// Choisit le mode de chauffage.
    SetHeatingMode(HeatingMode),
    /// Verrouille avec `true`, déverrouille avec `false`.
    SetLock(bool),
    /// Lance la lecture avec `true`, la met en pause avec `false`.
    SetPlaying(bool),
    /// Règle le volume du son.
    SetVolume(Percent),
    /// Commande un aspirateur.
    SetVacuum(VacuumOrder),
}

impl Command {
    /// L'état attendu une fois la commande confirmée.
    pub fn target_state(self) -> State {
        match self {
            Self::SetPower(on) => State::Power(on),
            Self::SetBrightness(level) => State::Brightness(level),
            Self::SetColorTemperature(mired) => State::ColorTemperature(mired),
            Self::SetColor(color) => State::Color(color),
            Self::SetCoverPosition(open) => State::CoverPosition(open),
            Self::SetTargetTemperature(target) => State::TargetTemperature(target),
            Self::SetHeatingMode(mode) => State::HeatingMode(mode),
            Self::SetLock(locked) => State::Lock(locked),
            Self::SetPlaying(playing) => State::Playing(playing),
            Self::SetVolume(level) => State::Volume(level),
            Self::SetVacuum(order) => State::Vacuum(match order {
                VacuumOrder::Clean => Vacuum::Cleaning,
                VacuumOrder::Pause => Vacuum::Paused,
                VacuumOrder::Dock => Vacuum::Docked,
            }),
        }
    }
}

/// L'avancement d'une commande, visible dans l'interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CommandStatus {
    /// Reçue par Genkano.
    Requested,
    /// Envoyée à l'appareil.
    Sent,
    /// L'appareil a rapporté l'état attendu.
    Confirmed,
    /// La commande n'a pas abouti.
    Failed {
        /// Explication destinée à la personne.
        reason: String,
    },
}

/// Le passage demandé n'existe pas dans le cycle d'une commande.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("une commande ne passe pas de {from:?} à {to:?}")]
pub struct InvalidTransition {
    from: CommandStatus,
    to: CommandStatus,
}

/// Une commande et son avancement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandRecord {
    id: CommandId,
    device: DeviceId,
    command: Command,
    status: CommandStatus,
}

impl CommandRecord {
    /// Enregistre une commande qui vient d'être demandée.
    pub fn new(id: CommandId, device: DeviceId, command: Command) -> Self {
        Self { id, device, command, status: CommandStatus::Requested }
    }

    /// Identifiant de la commande.
    pub fn id(&self) -> CommandId {
        self.id
    }

    /// L'appareil visé.
    pub fn device(&self) -> &DeviceId {
        &self.device
    }

    /// L'ordre donné.
    pub fn command(&self) -> Command {
        self.command
    }

    /// L'avancement actuel.
    pub fn status(&self) -> &CommandStatus {
        &self.status
    }

    /// Fait avancer la commande : demandée, envoyée, puis confirmée. L'échec
    /// est possible tant qu'elle n'est pas terminée.
    pub fn advance(&mut self, to: CommandStatus) -> Result<(), InvalidTransition> {
        use CommandStatus::{Confirmed, Failed, Requested, Sent};
        match (&self.status, &to) {
            (Requested, Sent) | (Sent, Confirmed) | (Requested | Sent, Failed { .. }) => {
                self.status = to;
                Ok(())
            }
            _ => Err(InvalidTransition { from: self.status.clone(), to }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> CommandRecord {
        CommandRecord::new(CommandId(1), DeviceId::new("lampe").unwrap(), Command::SetPower(true))
    }

    #[test]
    fn a_command_is_sent_then_confirmed() {
        let mut record = record();
        assert!(record.advance(CommandStatus::Confirmed).is_err());
        record.advance(CommandStatus::Sent).unwrap();
        record.advance(CommandStatus::Confirmed).unwrap();
        assert_eq!(record.status(), &CommandStatus::Confirmed);
    }

    #[test]
    fn a_finished_command_does_not_change() {
        let failed = CommandStatus::Failed { reason: "appareil muet".into() };
        let mut record = record();
        record.advance(failed.clone()).unwrap();
        assert!(record.advance(CommandStatus::Sent).is_err());
        assert_eq!(record.status(), &failed);
    }
}
