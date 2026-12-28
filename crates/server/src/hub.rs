//! L'état de la maison en mémoire, partagé avec toutes les interfaces.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use axum::extract::ws::Utf8Bytes;
use rusty_home_model::{Command, Device, DeviceId, DeviceStates, Event, EventKind, Home, State};
use rusty_home_zigbee::Update;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

/// Messages gardés pour une interface lente. Au-delà, elle reçoit l'état complet.
const BACKLOG: usize = 1024;

/// Un message pour l'interface.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message<'a> {
    /// Tout l'état, à la connexion et quand la liste des appareils change.
    Snapshot {
        /// La maison est simulée.
        simulated: bool,
        /// Les appareils sont joignables par le serveur.
        online: bool,
        home: &'a Home,
        states: BTreeMap<&'a str, Vec<State>>,
        unavailable: &'a BTreeSet<DeviceId>,
    },
    Online {
        online: bool,
    },
    Event {
        event: &'a Event,
    },
    Rejected {
        reason: &'a str,
    },
}

struct World {
    simulated: bool,
    online: bool,
    home: Home,
    states: BTreeMap<DeviceId, DeviceStates>,
    unavailable: BTreeSet<DeviceId>,
}

/// L'état de la maison et ses abonnés.
pub struct Hub {
    world: Mutex<World>,
    messages: broadcast::Sender<Utf8Bytes>,
    commands: mpsc::Sender<(DeviceId, Command)>,
}

impl Hub {
    /// Crée l'état d'une maison. Les commandes acceptées partent dans `commands`.
    pub(crate) fn new(
        simulated: bool,
        home: Home,
        states: BTreeMap<DeviceId, DeviceStates>,
        commands: mpsc::Sender<(DeviceId, Command)>,
    ) -> Self {
        let world = World { simulated, online: simulated, home, states, unavailable: BTreeSet::new() };
        Self { world: Mutex::new(world), messages: broadcast::channel(BACKLOG).0, commands }
    }

    /// L'état complet, puis tous les changements qui le suivent, sans trou.
    pub(crate) fn subscribe(&self) -> (Utf8Bytes, broadcast::Receiver<Utf8Bytes>) {
        let world = self.world();
        (world.snapshot(), self.messages.subscribe())
    }

    /// Enregistre un changement et le transmet aux interfaces.
    pub(crate) fn apply(&self, update: Update) {
        // Le verrou couvre l'envoi : l'ordre des messages est celui des changements.
        let mut world = self.world();
        let message = match update {
            Update::Online(online) => {
                world.online = online;
                encode(&Message::Online { online })
            }
            Update::Devices(devices) => {
                world.set_devices(devices);
                world.snapshot()
            }
            Update::Event(event) => {
                match &event.kind {
                    EventKind::StateChanged(state) => {
                        world.states.entry(event.device.clone()).or_default().set(*state);
                    }
                    EventKind::AvailabilityChanged(true) => {
                        world.unavailable.remove(&event.device);
                    }
                    EventKind::AvailabilityChanged(false) => {
                        world.unavailable.insert(event.device.clone());
                    }
                    EventKind::CommandUpdated { .. } => {}
                }
                encode(&Message::Event { event: &event })
            }
        };
        // Une erreur veut dire qu'aucune interface n'est ouverte.
        let _ = self.messages.send(message);
    }

    /// Transmet une commande à l'appareil, ou rend le refus à afficher.
    pub(crate) async fn command(&self, device: DeviceId, command: Command) -> Result<(), Utf8Bytes> {
        let checked = match self.world().home.device(&device) {
            Some(known) => known.accepts(command).map_err(|error| error.to_string()),
            None => Err(format!("l'appareil {device} n'existe pas")),
        };
        checked.map_err(|reason| rejected(&reason))?;
        self.commands.send((device, command)).await.map_err(|_| rejected("le serveur s'arrête"))
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl World {
    fn snapshot(&self) -> Utf8Bytes {
        encode(&Message::Snapshot {
            simulated: self.simulated,
            online: self.online,
            home: &self.home,
            states: self.states.iter().map(|(id, states)| (id.as_str(), states.iter().collect())).collect(),
            unavailable: &self.unavailable,
        })
    }

    /// Remplace les appareils. Ceux qui restent gardent leur place et leurs valeurs.
    fn set_devices(&mut self, devices: Vec<Device>) {
        let old = std::mem::take(&mut self.home);
        for floor in old.floors() {
            if let Err(error) = self.home.add_floor(floor.clone()) {
                tracing::error!(%error, "étage perdu");
            }
        }
        for mut device in devices {
            device.placement = old.device(&device.id).and_then(|known| known.placement.clone());
            if let Err(error) = self.home.add_device(device) {
                tracing::warn!(%error, "appareil ignoré");
            }
        }
        self.states.retain(|id, _| self.home.device(id).is_some());
        self.unavailable.retain(|id| self.home.device(id).is_some());
    }
}

pub(crate) fn rejected(reason: &str) -> Utf8Bytes {
    encode(&Message::Rejected { reason })
}

fn encode(message: &Message<'_>) -> Utf8Bytes {
    match serde_json::to_string(message) {
        Ok(json) => json.into(),
        Err(error) => {
            tracing::error!(%error, "message impossible à écrire");
            Utf8Bytes::from_static("{}")
        }
    }
}

#[cfg(test)]
mod tests {
    use rusty_home_model::{Capability, Floor, FloorId, Placement, Position, Rect, Room, RoomId};
    use serde_json::{Value, json};

    use super::*;

    fn lamp(id: &str, name: &str) -> Device {
        let capabilities = BTreeSet::from([Capability::Power]);
        Device { id: DeviceId::new(id).unwrap(), name: name.into(), placement: None, capabilities }
    }

    fn event(id: &str, kind: EventKind) -> Update {
        Update::Event(Event { at_ms: 1, device: DeviceId::new(id).unwrap(), kind })
    }

    fn hub() -> (Hub, mpsc::Receiver<(DeviceId, Command)>) {
        let mut floor = Floor::new(FloorId::new("rdc").unwrap(), "Rez-de-chaussée", 500, 500);
        let area = Rect { x: 0, y: 0, width: 500, length: 500 };
        floor.add_room(Room { id: RoomId::new("salon").unwrap(), name: "Salon".into(), area }).unwrap();
        let mut home = Home::default();
        home.add_floor(floor).unwrap();
        let place = Placement { room: RoomId::new("salon").unwrap(), position: Position { x: 1, y: 2 } };
        home.add_device(Device { placement: Some(place), ..lamp("a", "A") }).unwrap();
        home.add_device(lamp("b", "B")).unwrap();
        let (commands, received) = mpsc::channel(4);
        (Hub::new(false, home, BTreeMap::new(), commands), received)
    }

    fn json(message: &Utf8Bytes) -> Value {
        serde_json::from_str(message).unwrap()
    }

    #[test]
    fn a_new_subscriber_gets_the_current_state() {
        let (hub, _commands) = hub();
        hub.apply(Update::Online(true));
        hub.apply(event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(event("b", EventKind::AvailabilityChanged(false)));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["online"], true);
        assert_eq!(snapshot["states"], json!({"a": [{"capability": "power", "value": true}]}));
        assert_eq!(snapshot["unavailable"], json!(["b"]));
    }

    #[test]
    fn changes_reach_the_subscribers() {
        let (hub, _commands) = hub();
        let (_, mut messages) = hub.subscribe();
        hub.apply(event("a", EventKind::StateChanged(State::Power(true))));
        let message = json(&messages.try_recv().unwrap());
        assert_eq!(message["type"], "event");
        assert_eq!(message["event"]["data"], json!({"capability": "power", "value": true}));
    }

    #[test]
    fn devices_keep_their_place_when_the_list_changes() {
        let (hub, _commands) = hub();
        hub.apply(event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(event("b", EventKind::StateChanged(State::Power(true))));
        hub.apply(Update::Devices(vec![lamp("a", "Lustre"), lamp("c", "C")]));
        let snapshot = json(&hub.subscribe().0);
        let devices = &snapshot["home"]["devices"];
        assert_eq!(devices[0]["name"], "Lustre");
        assert_eq!(devices[0]["placement"]["room"], "salon");
        assert_eq!(devices[1]["id"], "c");
        assert_eq!(snapshot["states"].as_object().unwrap().len(), 1);
        assert_eq!(snapshot["home"]["floors"][0]["id"], "rdc");
    }

    #[tokio::test]
    async fn impossible_commands_are_refused() {
        let (hub, mut commands) = hub();
        let id = |id| DeviceId::new(id).unwrap();
        hub.command(id("a"), Command::SetPower(true)).await.unwrap();
        assert_eq!(commands.try_recv().unwrap(), (id("a"), Command::SetPower(true)));
        let refused = hub.command(id("a"), Command::SetLock(true)).await.unwrap_err();
        assert_eq!(json(&refused)["type"], "rejected");
        assert!(hub.command(id("z"), Command::SetPower(true)).await.is_err());
        assert!(commands.try_recv().is_err());
    }
}
