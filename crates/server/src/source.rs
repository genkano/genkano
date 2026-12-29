//! D'où viennent les appareils : une maison simulée, ou Zigbee2MQTT et un serveur Matter.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusty_home_link::Update;
use rusty_home_model::{Capability, DeviceId, DeviceStates};
use rusty_home_sim::SimulatedHome;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

use crate::Hub;
use crate::automations::follow_automations;
use crate::extensions::start_extensions;
use crate::history::{Measure, Recorder, measured, record};
use crate::hub::SourceNetwork;
use crate::store::{Store, StoreError};

const QUEUE: usize = 256;
/// Temps entre deux mesures de la maison simulée.
const SIMULATION_STEP: Duration = Duration::from_millis(500);

/// Le passé inventé de la maison simulée.
const PAST_MS: u64 = 24 * 60 * 60 * 1000;
const PAST_STEP_MS: u64 = 5000;

/// L'énergie inventée avant cette journée, pour comparer des semaines et des mois.
const PAST_DAYS: i64 = 62;

/// L'énergie de chaque prise, heure par heure. Le soir compte plus que la nuit,
/// et chaque jour diffère un peu.
fn simulated_energy(simulation: &SimulatedHome, before_s: i64) -> Vec<(DeviceId, i64, i64)> {
    let last = before_s.div_euclid(3600);
    let meters = simulation.home().devices().filter(|device| device.capabilities.contains(&Capability::Consumption));
    meters
        .zip(0i64..)
        .flat_map(|(device, n)| {
            let usual = 4 + n * n * 7 % 61;
            (last - PAST_DAYS * 24..last).map(move |hour| {
                let (day, clock) = (hour.div_euclid(24), hour.rem_euclid(24));
                let busy = match clock {
                    17..22 => 6,
                    6..23 => 3,
                    _ => 1,
                };
                let mood = 70 + (day * 37 + n * 53).rem_euclid(61);
                (device.id.clone(), hour * 3600, usual * busy * mood * 3600 / 250)
            })
        })
        .collect()
}

fn simulated_measures(simulation: &SimulatedHome) -> Vec<Measure> {
    let devices = simulation.home().devices();
    devices
        .flat_map(|device| device.capabilities.iter().map(move |&capability| (&device.id, capability)))
        .filter_map(|(id, capability)| Some((id.clone(), capability, measured(simulation.state(id, capability)?)?)))
        .collect()
}

/// Démarre une maison simulée.
pub fn simulate() -> Result<Arc<Hub>, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let now = u64::try_from(now)?;
    let store = Arc::new(Store::open(":memory:".as_ref())?);
    let mut simulation = SimulatedHome::new(1, now.saturating_sub(PAST_MS))?;
    // Une journée passée d'avance, pour que les courbes ne soient pas vides.
    let mut recorder = Recorder::default();
    for step in 0..PAST_MS / PAST_STEP_MS {
        let _ = simulation.tick(PAST_STEP_MS);
        if step % 6 > 0 {
            continue;
        }
        let at_s = i64::try_from((now - PAST_MS + step * PAST_STEP_MS) / 1000)?;
        if let Some((at_s, slots)) = recorder.sample(at_s, simulated_measures(&simulation)) {
            store.save_slots_now(at_s, &slots)?;
        }
    }
    store.save_past_energy(&simulated_energy(&simulation, i64::try_from((now - PAST_MS) / 1000)?))?;
    let mut states = BTreeMap::new();
    for device in simulation.home().devices() {
        let mut known = DeviceStates::default();
        for state in device.capabilities.iter().filter_map(|&capability| simulation.state(&device.id, capability)) {
            known.set(state);
        }
        states.insert(device.id.clone(), known);
    }
    let (commands, mut requested) = mpsc::channel(QUEUE);
    let (hub, orders) = Hub::simulated(store, simulation.home().clone(), states, commands)?;
    let hub = Arc::new(hub);
    tokio::spawn(follow_automations(Arc::downgrade(&hub), orders));
    tokio::spawn(record(Arc::downgrade(&hub)));
    tokio::spawn(start_extensions(Arc::downgrade(&hub)));
    let shared = Arc::downgrade(&hub);
    tokio::spawn(async move {
        let mut clock = interval(SIMULATION_STEP);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let events = tokio::select! {
                command = requested.recv() => {
                    let Some((device, command)) = command else { return };
                    simulation.execute(&device, command).unwrap_or_else(|error| {
                        tracing::warn!(%error, "commande refusée par la simulation");
                        Vec::new()
                    })
                }
                _ = clock.tick() => {
                    let step = u64::try_from(SIMULATION_STEP.as_millis()).unwrap_or(u64::MAX);
                    simulation.tick(step)
                }
            };
            let Some(hub) = shared.upgrade() else { return };
            for event in events {
                hub.apply(rusty_home_zigbee::Update::Event(event));
            }
        }
    });
    Ok(hub)
}

/// Relie de vrais appareils et les pose sur le plan enregistré.
pub fn real(
    zigbee: Option<rusty_home_zigbee::Config>,
    matter: Option<rusty_home_matter::Config>,
    store: Arc<Store>,
) -> Result<Arc<Hub>, StoreError> {
    let (zigbee, zigbee_updates) = zigbee.map(rusty_home_zigbee::connect).unzip();
    let (matter, matter_updates) = matter.map(rusty_home_matter::connect).unzip();
    let (hub, orders) = Hub::real(store, zigbee, matter)?;
    let hub = Arc::new(hub);
    tokio::spawn(follow_automations(Arc::downgrade(&hub), orders));
    tokio::spawn(record(Arc::downgrade(&hub)));
    tokio::spawn(start_extensions(Arc::downgrade(&hub)));
    if let Some(updates) = zigbee_updates {
        tokio::spawn(follow(Arc::downgrade(&hub), updates));
    }
    if let Some(updates) = matter_updates {
        tokio::spawn(follow(Arc::downgrade(&hub), updates));
    }
    Ok(hub)
}

async fn follow<N: SourceNetwork>(hub: Weak<Hub>, mut updates: mpsc::Receiver<Update<N>>) {
    while let Some(update) = updates.recv().await {
        let Some(hub) = hub.upgrade() else { return };
        hub.apply(update);
    }
}
