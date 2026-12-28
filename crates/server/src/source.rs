//! D'où viennent les appareils : une maison simulée ou Zigbee2MQTT.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusty_home_model::{CommandId, DeviceStates};
use rusty_home_sim::SimulatedHome;
use rusty_home_zigbee::{Config, Update, connect};
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

use crate::Hub;
use crate::store::{Store, StoreError};

const QUEUE: usize = 256;
/// Temps entre deux mesures de la maison simulée.
const SIMULATION_STEP: Duration = Duration::from_millis(500);

/// Démarre une maison simulée.
pub fn simulate() -> Result<Arc<Hub>, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let mut simulation = SimulatedHome::new(1, u64::try_from(now)?)?;
    let mut states = BTreeMap::new();
    for device in simulation.home().devices() {
        let mut known = DeviceStates::default();
        for state in device.capabilities.iter().filter_map(|&capability| simulation.state(&device.id, capability)) {
            known.set(state);
        }
        states.insert(device.id.clone(), known);
    }
    let (commands, mut requested) = mpsc::channel(QUEUE);
    let hub = Arc::new(Hub::simulated(simulation.home().clone(), states, commands));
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
                    simulation.tick(step).into_iter().collect()
                }
            };
            let Some(hub) = shared.upgrade() else { return };
            for event in events {
                hub.apply(Update::Event(event));
            }
        }
    });
    Ok(hub)
}

/// Relie les appareils d'un Zigbee2MQTT et les pose sur le plan enregistré.
pub fn zigbee(config: Config, store: Arc<Store>) -> Result<Arc<Hub>, StoreError> {
    let (commands, mut requested) = mpsc::channel(QUEUE);
    let hub = Arc::new(Hub::real(store, commands)?);
    let (zigbee, mut updates) = connect(config);
    tokio::spawn(async move {
        let mut next = 1;
        while let Some((device, command)) = requested.recv().await {
            if zigbee.send(CommandId(next), device, command).await.is_err() {
                return;
            }
            next += 1;
        }
    });
    let shared = Arc::downgrade(&hub);
    tokio::spawn(async move {
        while let Some(update) = updates.recv().await {
            let Some(hub) = shared.upgrade() else { return };
            hub.apply(update);
        }
    });
    Ok(hub)
}
