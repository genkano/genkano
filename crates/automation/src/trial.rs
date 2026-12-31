//! Joue une automatisation pour voir, sans rien envoyer.

use std::collections::BTreeMap;

use genkano_model::{Capability, Celsius, Command, DeviceId, Lux, Mired, Percent, State, Watts};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::calendar::{Calendar, Days, TimeOfDay};
use crate::definition::{Automation, Trigger};
use crate::engine::{Around, AutomationId, Effect, House, Loaded, Now, next_passage};
use crate::scene::{Scene, SceneId};
use crate::trace::{Problem, Trace};

/// Ce qu'il faut jouer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    /// L'automatisation, enregistrée ou non.
    pub automation: Automation,
    /// Le numéro du déclencheur à jouer.
    pub trigger: usize,
    /// L'heure à laquelle le jouer, ou maintenant. Un horaire garde la sienne.
    #[serde(default)]
    pub time: Option<TimeOfDay>,
    /// Continue même si les conditions du début ne sont pas vraies.
    #[serde(default)]
    pub forced: bool,
}

/// L'essai n'est pas possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(rename_all = "snake_case")]
pub enum Unplayable {
    /// Ce déclencheur n'existe pas.
    #[error("Ce déclencheur n'existe pas.")]
    NoTrigger,
    /// L'horaire ne vient jamais, le plus souvent parce que le lieu manque.
    #[error("L'heure du soleil est inconnue ici. Indique d'abord le lieu de la maison.")]
    NoPassage,
}

/// La maison, avec ce que l'essai y change.
struct Stand<'a, H> {
    house: &'a H,
    states: BTreeMap<(DeviceId, Capability), State>,
    available: Option<(DeviceId, bool)>,
    occupied: Option<bool>,
}

impl<H: House> House for Stand<'_, H> {
    fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
        let changed = self.states.get(&(device.clone(), capability)).copied();
        changed.or_else(|| self.house.state(device, capability))
    }

    fn available(&self, device: &DeviceId) -> Option<bool> {
        match &self.available {
            Some((changed, available)) if changed == device => Some(*available),
            _ => self.house.available(device),
        }
    }

    fn occupied(&self) -> Option<bool> {
        self.occupied.or_else(|| self.house.occupied())
    }

    fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.house.scene(id)
    }
}

impl<H> Stand<'_, H> {
    fn set(&mut self, device: &DeviceId, state: State) {
        self.states.insert((device.clone(), state.capability()), state);
    }

    /// Met la maison dans l'état que le déclencheur attend.
    fn cause(&mut self, trigger: &Trigger) {
        match trigger {
            Trigger::State { device, test, .. } => {
                let limit = test.state();
                let state = [limit, nudged(limit, 1), nudged(limit, -1)].into_iter().find(|state| test.passes(*state));
                self.set(device, state.unwrap_or(limit));
            }
            Trigger::Availability { device, available, .. } => self.available = Some((device.clone(), *available)),
            Trigger::Presence { home, .. } => self.occupied = Some(*home),
            Trigger::Action { .. } | Trigger::Time { .. } | Trigger::Sun { .. } => {}
        }
    }

    /// L'appareil a obéi.
    fn obey(&mut self, device: &DeviceId, command: Command) {
        match command {
            Command::SetBrightness(Percent::MIN) => return self.set(device, State::Power(false)),
            Command::SetBrightness(_) => self.set(device, State::Power(true)),
            _ => {}
        }
        self.set(device, command.target_state());
    }
}

/// La valeur juste à côté, si elle existe.
fn nudged(state: State, by: i64) -> State {
    let near = match state {
        State::Brightness(value) => Percent::try_from(i64::from(value.get()) + by).map(State::Brightness),
        State::CoverPosition(value) => Percent::try_from(i64::from(value.get()) + by).map(State::CoverPosition),
        State::Volume(value) => Percent::try_from(i64::from(value.get()) + by).map(State::Volume),
        State::Humidity(value) => Percent::try_from(i64::from(value.get()) + by).map(State::Humidity),
        State::Battery(value) => Percent::try_from(i64::from(value.get()) + by).map(State::Battery),
        State::ColorTemperature(value) => Mired::try_from(i64::from(value.get()) + by).map(State::ColorTemperature),
        State::TargetTemperature(value) => Celsius::try_from(i64::from(value.get()) + by).map(State::TargetTemperature),
        State::Temperature(value) => Celsius::try_from(i64::from(value.get()) + by).map(State::Temperature),
        State::Illuminance(value) => Lux::try_from(i64::from(value.get()) + by).map(State::Illuminance),
        State::Consumption(value) => Watts::try_from(i64::from(value.get()) + by).map(State::Consumption),
        _ => return state,
    };
    near.unwrap_or(state)
}

/// Joue un déclencheur jusqu'au bout, attentes comprises. `refusal` dit pourquoi
/// un appareil n'exécuterait pas une commande.
pub(crate) fn play(
    Trial { automation, trigger: index, time, forced }: Trial,
    now: Timestamp,
    calendar: &Calendar,
    house: &impl House,
    refusal: impl Fn(&DeviceId, Command) -> Option<String>,
) -> Result<Trace, Unplayable> {
    let trigger = automation.triggers.get(index).ok_or(Unplayable::NoTrigger)?;
    let start = match trigger {
        Trigger::Time { .. } | Trigger::Sun { .. } => next_passage(trigger, calendar, now),
        _ => time.map_or(Some(now), |time| calendar.next_time(time, &Days::default(), now)),
    };
    let mut now = Now { ms: 0, wall: start.ok_or(Unplayable::NoPassage)? };
    let mut stand = Stand { house, states: BTreeMap::new(), available: None, occupied: None };
    stand.cause(trigger);
    let mut loaded = Loaded::new(automation, &Around { house: &stand, calendar, now });
    let id = AutomationId(0);
    let mut effects = Vec::new();
    loaded.play(id, index, forced, &Around { house: &stand, calendar, now }, &mut effects);
    loop {
        for effect in effects.drain(..) {
            let Effect::Command { origin, device, command, .. } = effect else { continue };
            match refusal(&device, command) {
                Some(reason) => loaded.traces.problem(origin, Problem { device: Some(device), reason }),
                None => stand.obey(&device, command),
            }
        }
        let Some(run) = loaded.runs.pop() else { break };
        now = Now { ms: run.wake.at, wall: run.wake.until };
        loaded.advance(id, run.trace, run.step, &Around { house: &stand, calendar, now }, &mut effects);
    }
    // `play` laisse toujours exactement une trace.
    loaded.traces.iter().next().cloned().ok_or(Unplayable::NoTrigger)
}
