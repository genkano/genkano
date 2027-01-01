use std::collections::BTreeMap;

use genkano_model::{
    Capability, Command, CommandId, CommandRecord, CommandStatus, DeviceId, Event, EventKind, State, Vacuum,
};

/// Délai de confirmation habituel.
const CONFIRM_MS: u64 = 10_000;
/// Un volet confirme à la fin de sa course, et un aspirateur se prépare parfois
/// avant de partir.
const SLOW_CONFIRM_MS: u64 = 120_000;
/// Un volet s'arrête rarement au pour cent près.
const COVER_TOLERANCE: u8 = 2;
/// Un appareil range le volume dans ses propres crans.
const VOLUME_TOLERANCE: u8 = 3;

/// Suit les commandes jusqu'à leur confirmation ou leur échec.
#[derive(Debug, Default)]
pub struct Commands(BTreeMap<CommandId, Pending>);

#[derive(Debug)]
struct Pending {
    record: CommandRecord,
    expected: State,
    deadline_ms: u64,
}

impl Commands {
    /// Suit une nouvelle commande. `expected` est la valeur que l'appareil
    /// rapportera, ou la raison pour laquelle rien n'est envoyé.
    pub fn start(
        &mut self,
        id: CommandId,
        device: DeviceId,
        command: Command,
        expected: Result<State, String>,
        now_ms: u64,
    ) -> Vec<Event> {
        let mut record = CommandRecord::new(id, device, command);
        let mut events = vec![event(&record, now_ms)];
        match expected {
            Err(reason) => events.extend(advance(&mut record, CommandStatus::Failed { reason }, now_ms)),
            Ok(expected) => {
                let capability = expected.capability();
                // Une nouvelle commande remplace celle qui attend sur le même réglage.
                let same = |p: &Pending| p.record.device() == record.device() && p.expected.capability() == capability;
                let old = self.0.extract_if(.., |_, pending| same(pending)).collect();
                events.extend(fail(old, "une commande plus récente l'a remplacée", now_ms));
                events.extend(advance(&mut record, CommandStatus::Sent, now_ms));
                let slow = matches!(capability, Capability::CoverPosition | Capability::Vacuum);
                let delay = if slow { SLOW_CONFIRM_MS } else { CONFIRM_MS };
                self.0.insert(id, Pending { record, expected, deadline_ms: now_ms.saturating_add(delay) });
            }
        }
        events
    }

    /// Confirme les commandes qui attendaient cette valeur.
    pub fn reported(&mut self, device: &DeviceId, state: State, now_ms: u64) -> Vec<Event> {
        let done = self.0.extract_if(.., |_, p| p.record.device() == device && matches(p.expected, state));
        done.filter_map(|(_, mut pending)| advance(&mut pending.record, CommandStatus::Confirmed, now_ms)).collect()
    }

    /// Fait échouer les commandes restées sans confirmation.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Event> {
        let late = self.0.extract_if(.., |_, pending| pending.deadline_ms <= now_ms).collect();
        fail(late, "l'appareil n'a pas confirmé la commande", now_ms)
    }

    /// Fait échouer une commande, si elle attend encore.
    pub fn fail(&mut self, id: CommandId, reason: &str, now_ms: u64) -> Vec<Event> {
        fail(self.0.remove_entry(&id).into_iter().collect(), reason, now_ms)
    }

    /// Aucune commande n'attend.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// L'appareil visé par une commande en attente.
    pub fn device(&self, id: CommandId) -> Option<&DeviceId> {
        self.0.get(&id).map(|pending| pending.record.device())
    }
}

fn fail(commands: Vec<(CommandId, Pending)>, reason: &str, now_ms: u64) -> Vec<Event> {
    let failed = CommandStatus::Failed { reason: reason.into() };
    commands.into_iter().filter_map(|(_, mut pending)| advance(&mut pending.record, failed.clone(), now_ms)).collect()
}

/// Fait avancer la commande et rend l'événement correspondant.
fn advance(record: &mut CommandRecord, to: CommandStatus, now_ms: u64) -> Option<Event> {
    record.advance(to).ok().map(|()| event(record, now_ms))
}

fn event(record: &CommandRecord, at_ms: u64) -> Event {
    let kind = EventKind::CommandUpdated { id: record.id(), status: record.status().clone() };
    Event { at_ms, device: record.device().clone(), kind }
}

fn matches(expected: State, reported: State) -> bool {
    match (expected, reported) {
        (State::CoverPosition(expected), State::CoverPosition(reported)) => {
            expected.get().abs_diff(reported.get()) <= COVER_TOLERANCE
        }
        (State::Volume(expected), State::Volume(reported)) => {
            expected.get().abs_diff(reported.get()) <= VOLUME_TOLERANCE
        }
        // Un appareil arrondit la couleur à sa façon.
        (State::Color(expected), State::Color(reported)) => expected.is_near(reported),
        // Il a obéi dès qu'il prend le chemin de sa base, même s'il en est loin.
        (State::Vacuum(Vacuum::Docked), State::Vacuum(Vacuum::Returning)) => true,
        _ => expected == reported,
    }
}

#[cfg(test)]
mod tests {
    use genkano_model::{Percent, VacuumOrder};

    use super::*;

    fn statuses(events: Vec<Event>) -> Vec<(u64, CommandStatus)> {
        let status = |event: Event| match event.kind {
            EventKind::CommandUpdated { id, status } => Some((id.0, status)),
            _ => None,
        };
        events.into_iter().filter_map(status).collect()
    }

    #[test]
    fn a_command_ends_once() {
        let lamp = DeviceId::new("lampe").unwrap();
        let mut commands = Commands::default();
        let on = Command::SetPower(true);
        commands.start(CommandId(1), lamp.clone(), on, Ok(on.target_state()), 0);
        assert_eq!(commands.device(CommandId(1)), Some(&lamp));
        let done = commands.reported(&lamp, State::Power(true), 1);
        assert_eq!(statuses(done), [(1, CommandStatus::Confirmed)]);
        assert!(commands.fail(CommandId(1), "trop tard", 2).is_empty());

        commands.start(CommandId(2), lamp, on, Ok(on.target_state()), 0);
        assert!(commands.expire(CONFIRM_MS - 1).is_empty());
        assert!(matches!(statuses(commands.expire(CONFIRM_MS))[..], [(2, CommandStatus::Failed { .. })]));
    }

    #[test]
    fn a_cover_has_more_time_and_some_tolerance() {
        let cover = DeviceId::new("volet").unwrap();
        let mut commands = Commands::default();
        let half = Command::SetCoverPosition(Percent::new(50).unwrap());
        commands.start(CommandId(1), cover.clone(), half, Ok(half.target_state()), 0);
        assert!(commands.expire(CONFIRM_MS).is_empty());
        let near = |value| State::CoverPosition(Percent::new(value).unwrap());
        assert!(commands.reported(&cover, near(47), 1).is_empty());
        assert_eq!(commands.reported(&cover, near(48), 1).len(), 1);
    }

    #[test]
    fn a_vacuum_on_its_way_home_has_obeyed() {
        let vacuum = DeviceId::new("aspirateur").unwrap();
        let mut commands = Commands::default();
        let home = Command::SetVacuum(VacuumOrder::Dock);
        commands.start(CommandId(1), vacuum.clone(), home, Ok(home.target_state()), 0);
        assert!(commands.reported(&vacuum, State::Vacuum(Vacuum::Paused), 1).is_empty());
        assert_eq!(commands.reported(&vacuum, State::Vacuum(Vacuum::Returning), 1).len(), 1);
    }
}
