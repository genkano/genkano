//! Maison simulée : même graine, même maison, mêmes événements.
//!
//! Une entité est une capacité d'un appareil. La maison compte 20 pièces de
//! 27 entités, plus une serrure, des détecteurs de danger et une télécommande.

mod builder;
mod rng;

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use rusty_home_model::{
    Capability, Celsius, Color, Command, CommandId, CommandRecord, CommandStatus, DeviceId, DeviceStates, Event,
    EventKind, HeatingMode, Home, Percent, State, UnsupportedCapability, Watts,
};

use rng::Rng;
use serde_json::json;

/// Un bouton sert une fois sur ce nombre de pas.
const PRESS_EVERY: usize = 60;

/// La simulation refuse une commande avant de l'envoyer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// L'appareil n'existe pas.
    UnknownDevice(DeviceId),
    /// L'appareil ne sait pas exécuter cette commande.
    Unsupported(UnsupportedCapability),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownDevice(id) => write!(f, "l'appareil {id} n'existe pas"),
            Self::Unsupported(error) => error.fmt(f),
        }
    }
}

impl Error for CommandError {}

/// Une maison simulée et l'état de ses appareils.
#[derive(Debug, Clone)]
pub struct SimulatedHome {
    home: Home,
    states: BTreeMap<DeviceId, DeviceStates>,
    /// Les capacités mesurées, qui changent sans commande.
    sensors: Vec<(DeviceId, Capability)>,
    offline: Vec<DeviceId>,
    rng: Rng,
    now_ms: u64,
    next_command: u64,
}

impl SimulatedHome {
    /// Construit la maison. `start_ms` est l'heure de départ de son horloge.
    pub fn new(seed: u64, start_ms: u64) -> Result<Self, Box<dyn Error>> {
        let home = builder::build()?;
        let mut rng = Rng::new(seed);
        let mut states = BTreeMap::new();
        let mut sensors = Vec::new();
        for device in home.devices() {
            let mut known = DeviceStates::default();
            for &capability in &device.capabilities {
                known.set(builder::initial_state(capability, &mut rng)?);
                if is_sensor(capability) {
                    sensors.push((device.id.clone(), capability));
                }
            }
            if let Some(heating) = heating(&known) {
                known.set(heating);
            }
            if switched_off(&known) {
                known.set(State::Consumption(Watts::MIN));
            }
            states.insert(device.id.clone(), known);
        }
        Ok(Self { home, states, sensors, offline: Vec::new(), rng, now_ms: start_ms, next_command: 1 })
    }

    /// Le plan et les appareils.
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// Le nombre d'entités.
    pub fn entity_count(&self) -> usize {
        self.home.devices().map(|device| device.capabilities.len()).sum()
    }

    /// La dernière valeur d'une capacité.
    pub fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
        self.states.get(device)?.get(capability)
    }

    /// La maison et toutes ses valeurs, au format attendu par l'interface.
    pub fn snapshot(&self) -> serde_json::Value {
        let states: BTreeMap<&str, Vec<State>> =
            self.states.iter().map(|(id, states)| (id.as_str(), states.iter().collect())).collect();
        json!({ "home": self.home, "states": states })
    }

    /// Rend un appareil joignable ou muet, pour tester les pannes.
    pub fn set_available(&mut self, device: &DeviceId, available: bool) -> Option<Event> {
        self.home.device(device)?;
        let was_available = !self.offline.contains(device);
        if was_available == available {
            return None;
        }
        if available {
            self.offline.retain(|id| id != device);
        } else {
            self.offline.push(device.clone());
        }
        Some(self.event(device, EventKind::AvailabilityChanged(available)))
    }

    /// Exécute une commande et rend les événements produits, dans l'ordre.
    ///
    /// Un appareil muet ne provoque pas d'erreur : la commande est envoyée puis échoue.
    pub fn execute(&mut self, device: &DeviceId, command: Command) -> Result<Vec<Event>, CommandError> {
        self.home
            .device(device)
            .ok_or_else(|| CommandError::UnknownDevice(device.clone()))?
            .accepts(command)
            .map_err(CommandError::Unsupported)?;

        let mut record = CommandRecord::new(CommandId(self.next_command), device.clone(), command);
        self.next_command += 1;
        let mut events = vec![self.command_event(&record)];
        self.advance(&mut record, CommandStatus::Sent, &mut events);
        if self.offline.contains(device) {
            let reason = "L'appareil ne répond pas".to_owned();
            self.advance(&mut record, CommandStatus::Failed { reason }, &mut events);
        } else {
            // Comme une vraie lampe : régler la luminosité allume, zéro éteint.
            let states = match command {
                Command::SetBrightness(Percent::MIN) => vec![State::Power(false)],
                Command::SetBrightness(_) => vec![State::Power(true), command.target_state()],
                Command::SetColorTemperature(_) => vec![command.target_state(), State::Color(Color::WHITE)],
                _ => vec![command.target_state()],
            };
            let known = self.home.device(device).map(|device| device.capabilities.clone()).unwrap_or_default();
            for state in states.into_iter().filter(|state| known.contains(&state.capability())) {
                events.extend(self.report(device, state));
            }
            events.extend(self.report_heating(device));
            if self.states.get(device).is_some_and(switched_off) {
                events.extend(self.report(device, State::Consumption(Watts::MIN)));
            }
            self.advance(&mut record, CommandStatus::Confirmed, &mut events);
        }
        Ok(events)
    }

    /// Avance l'horloge et fait varier un capteur au hasard, ou appuie parfois
    /// sur un bouton. Ne rend rien si l'appareil est muet ou si la mesure n'a
    /// pas changé.
    pub fn tick(&mut self, elapsed_ms: u64) -> Vec<Event> {
        self.now_ms = self.now_ms.saturating_add(elapsed_ms);
        if self.rng.below(PRESS_EVERY) == 0 {
            return self.press().into_iter().collect();
        }
        let index = self.rng.below(self.sensors.len());
        let Some((device, capability)) = self.sensors.get(index).cloned() else { return Vec::new() };
        let known = self.state(&device, capability).filter(|_| !self.offline.contains(&device));
        let Some(state) = known else { return Vec::new() };
        let off = self.states.get(&device).is_some_and(switched_off);
        let next = match drift(state, &mut self.rng) {
            State::Consumption(_) if off => State::Consumption(Watts::MIN),
            next => next,
        };
        let measured = self.report(&device, next);
        measured.into_iter().chain(self.report_heating(&device)).collect()
    }

    fn press(&mut self) -> Option<Event> {
        let remotes: Vec<_> = self.home.devices().filter(|device| !device.actions.is_empty()).collect();
        let remote = remotes.get(self.rng.below(remotes.len()))?;
        let action = remote.actions.iter().nth(self.rng.below(remote.actions.len()))?;
        if self.offline.contains(&remote.id) {
            return None;
        }
        Some(self.event(&remote.id, EventKind::ActionTriggered(action.clone())))
    }

    /// Un radiateur s'allume ou s'éteint selon sa consigne.
    fn report_heating(&mut self, device: &DeviceId) -> Option<Event> {
        let heating = heating(self.states.get(device)?)?;
        self.report(device, heating)
    }

    fn report(&mut self, device: &DeviceId, state: State) -> Option<Event> {
        let changed = self.states.get_mut(device)?.set(state);
        changed.then(|| self.event(device, EventKind::StateChanged(state)))
    }

    fn advance(&self, record: &mut CommandRecord, status: CommandStatus, events: &mut Vec<Event>) {
        let advanced = record.advance(status);
        debug_assert!(advanced.is_ok(), "la simulation suit le cycle d'une commande");
        events.push(self.command_event(record));
    }

    fn command_event(&self, record: &CommandRecord) -> Event {
        self.event(record.device(), EventKind::CommandUpdated { id: record.id(), status: record.status().clone() })
    }

    fn event(&self, device: &DeviceId, kind: EventKind) -> Event {
        Event { at_ms: self.now_ms, device: device.clone(), kind }
    }
}

/// Une prise éteinte ne consomme rien.
fn switched_off(states: &DeviceStates) -> bool {
    states.get(Capability::Power) == Some(State::Power(false)) && states.get(Capability::Consumption).is_some()
}

/// Un radiateur chauffe s'il n'est pas arrêté et qu'il fait trop froid.
fn heating(states: &DeviceStates) -> Option<State> {
    let on = states.get(Capability::HeatingMode)? != State::HeatingMode(HeatingMode::Off);
    let (State::TargetTemperature(target), State::Temperature(measured)) =
        (states.get(Capability::TargetTemperature)?, states.get(Capability::Temperature)?)
    else {
        return None;
    };
    Some(State::Heating(on && measured < target))
}

/// Les capacités qui varient seules. Une pile se vide trop lentement pour compter.
fn is_sensor(capability: Capability) -> bool {
    matches!(
        capability,
        Capability::Temperature
            | Capability::Humidity
            | Capability::Occupancy
            | Capability::Contact
            | Capability::Consumption
    )
}

/// La mesure suivante d'un capteur, proche de la précédente.
fn drift(state: State, rng: &mut Rng) -> State {
    let mut step = |value: i64, amplitude: i64| value + rng.between(-amplitude, amplitude);
    match state {
        State::Temperature(value) => {
            State::Temperature(Celsius::try_from(step(value.get().into(), 3).clamp(150, 280)).unwrap_or(value))
        }
        State::Humidity(value) => {
            State::Humidity(Percent::try_from(step(value.get().into(), 2).clamp(25, 75)).unwrap_or(value))
        }
        State::Consumption(value) => {
            State::Consumption(Watts::try_from(step(value.get().into(), 40).clamp(5, 400)).unwrap_or(value))
        }
        State::Occupancy(present) => State::Occupancy(!present),
        State::Contact(open) => State::Contact(!open),
        stable => stable,
    }
}
