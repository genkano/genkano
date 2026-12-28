//! L'état de la maison en mémoire, partagé avec toutes les interfaces.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::ws::Utf8Bytes;
use rusty_home_link::{Node, Update};
use rusty_home_matter::Matter;
use rusty_home_model::{Command, CommandId, Device, DeviceId, DeviceStates, Event, EventKind, Home, Plan, State};
use rusty_home_zigbee::Zigbee;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

use crate::history::{Measure, measured, now_s};
use crate::store::{Store, StoreError};

/// Messages gardés pour une interface lente. Au-delà, elle reçoit l'état complet.
const BACKLOG: usize = 1024;

/// Le programme qui relie des appareils.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    Zigbee,
    Matter,
}

/// Un message pour l'interface.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message<'a> {
    /// Tout l'état, à la connexion et quand la liste des appareils change.
    Snapshot {
        /// La maison est simulée.
        simulated: bool,
        /// Les programmes injoignables, parmi ceux que la maison utilise.
        offline: &'a BTreeSet<Source>,
        /// Le numéro du plan, à renvoyer pour le modifier.
        revision: u32,
        home: &'a Home,
        states: BTreeMap<&'a str, Vec<State>>,
        unavailable: &'a BTreeSet<DeviceId>,
        /// Le dernier appui sur les boutons de chaque appareil.
        actions: &'a BTreeMap<DeviceId, LastAction>,
        /// Absent si la maison n'utilise pas Zigbee.
        network: Option<NetworkView<'a>>,
        /// Absent si la maison n'utilise pas Matter.
        matter: Option<MatterView<'a>>,
    },
    Network {
        network: Option<NetworkView<'a>>,
    },
    Matter {
        matter: Option<MatterView<'a>>,
    },
    Offline {
        offline: &'a BTreeSet<Source>,
    },
    Event {
        event: &'a Event,
    },
    Rejected {
        reason: &'a str,
    },
    /// Envoyé régulièrement : son absence trahit une connexion coupée.
    Alive,
}

/// Le réseau Zigbee pour l'interface.
#[derive(Serialize)]
struct NetworkView<'a> {
    /// Secondes avant la fermeture du réseau. Une durée ne dépend pas de
    /// l'horloge du navigateur.
    open_s: Option<u64>,
    availability: bool,
    nodes: &'a [Node],
}

/// Le réseau Matter pour l'interface.
#[derive(Serialize)]
struct MatterView<'a> {
    bluetooth: bool,
    nodes: &'a [Node],
}

impl<'a> From<&'a rusty_home_matter::Network> for MatterView<'a> {
    fn from(network: &'a rusty_home_matter::Network) -> Self {
        Self { bluetooth: network.bluetooth, nodes: &network.nodes }
    }
}

impl<'a> From<&'a rusty_home_zigbee::Network> for NetworkView<'a> {
    fn from(network: &'a rusty_home_zigbee::Network) -> Self {
        let now_ms = u64::try_from(now_s()).unwrap_or_default() * 1000;
        let open_s = network.open_until_ms.map(|end| end.saturating_sub(now_ms) / 1000).filter(|&left| left > 0);
        Self { open_s, availability: network.availability, nodes: &network.nodes }
    }
}

/// Un appui sur un bouton.
#[derive(Serialize)]
struct LastAction {
    at_ms: u64,
    action: String,
}

pub(crate) struct World {
    simulated: bool,
    offline: BTreeSet<Source>,
    revision: u32,
    plan: Plan,
    home: Home,
    states: BTreeMap<DeviceId, DeviceStates>,
    unavailable: BTreeSet<DeviceId>,
    actions: BTreeMap<DeviceId, LastAction>,
    /// D'où vient chaque appareil. Vide pour une maison simulée.
    sources: BTreeMap<DeviceId, Source>,
    network: Option<rusty_home_zigbee::Network>,
    matter: Option<rusty_home_matter::Network>,
}

/// Le réseau d'une [`Source`], gardé dans l'état de la maison.
pub(crate) trait SourceNetwork {
    const SOURCE: Source;
    /// Garde ce réseau et rend le message qui l'annonce.
    fn keep(self, world: &mut World) -> Utf8Bytes;
}

impl SourceNetwork for rusty_home_zigbee::Network {
    const SOURCE: Source = Source::Zigbee;

    fn keep(self, world: &mut World) -> Utf8Bytes {
        let network = world.network.insert(self);
        encode(&Message::Network { network: Some((&*network).into()) })
    }
}

impl SourceNetwork for rusty_home_matter::Network {
    const SOURCE: Source = Source::Matter;

    fn keep(self, world: &mut World) -> Utf8Bytes {
        let network = world.matter.insert(self);
        encode(&Message::Matter { matter: Some((&*network).into()) })
    }
}

/// Où partent les commandes.
enum Links {
    Simulated(mpsc::Sender<(DeviceId, Command)>),
    Real { zigbee: Option<Zigbee>, matter: Option<Matter>, next: AtomicU64 },
}

/// L'état de la maison et ses abonnés.
pub struct Hub {
    world: Mutex<World>,
    messages: broadcast::Sender<Utf8Bytes>,
    links: Links,
    /// En mémoire seulement pour une maison simulée.
    store: Arc<Store>,
    /// Un seul plan s'enregistre à la fois.
    saving: tokio::sync::Mutex<()>,
}

/// Le nouveau plan n'a pas été enregistré.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PlanRefused {
    #[error("Le plan a été modifié sur un autre écran.")]
    Outdated,
    #[error("Le plan n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

impl Hub {
    /// Une maison simulée. Les commandes
    /// acceptées partent dans `commands`.
    pub(crate) fn simulated(
        store: Arc<Store>,
        home: Home,
        states: BTreeMap<DeviceId, DeviceStates>,
        commands: mpsc::Sender<(DeviceId, Command)>,
    ) -> Self {
        let plan = Plan::from(&home);
        let world = World {
            simulated: true,
            offline: BTreeSet::new(),
            revision: 0,
            plan,
            home,
            states,
            unavailable: BTreeSet::new(),
            actions: BTreeMap::new(),
            sources: BTreeMap::new(),
            network: None,
            matter: None,
        };
        Self::new(world, Links::Simulated(commands), store)
    }

    /// Une maison réelle, avec son plan enregistré. Les appareils arrivent ensuite.
    pub(crate) fn real(store: Arc<Store>, zigbee: Option<Zigbee>, matter: Option<Matter>) -> Result<Self, StoreError> {
        let (revision, plan) = store.plan()?.unwrap_or_default();
        let used = [(Source::Zigbee, zigbee.is_some()), (Source::Matter, matter.is_some())];
        let mut world = World {
            simulated: false,
            offline: used.into_iter().filter_map(|(source, used)| used.then_some(source)).collect(),
            revision,
            plan,
            home: Home::default(),
            states: BTreeMap::new(),
            unavailable: BTreeSet::new(),
            actions: BTreeMap::new(),
            sources: BTreeMap::new(),
            network: zigbee.is_some().then(Default::default),
            matter: matter.is_some().then(Default::default),
        };
        world.furnish(Vec::new());
        Ok(Self::new(world, Links::Real { zigbee, matter, next: AtomicU64::new(1) }, store))
    }

    fn new(world: World, links: Links, store: Arc<Store>) -> Self {
        let messages = broadcast::channel(BACKLOG).0;
        Self { world: Mutex::new(world), messages, links, store, saving: tokio::sync::Mutex::new(()) }
    }

    /// Remplace le plan, si `revision` est bien celle du plan actuel.
    pub(crate) async fn set_plan(&self, revision: u32, mut plan: Plan) -> Result<(), PlanRefused> {
        let _saving = self.saving.lock().await;
        {
            let world = self.world();
            if world.revision != revision {
                return Err(PlanRefused::Outdated);
            }
            plan.keep_absent(&world.plan, &world.home);
        }
        let revision = revision.wrapping_add(1);
        self.store.save_plan(revision, &plan).await?;
        let mut world = self.world();
        world.revision = revision;
        world.plan = plan;
        let devices = world.home.devices().cloned().collect();
        world.furnish(devices);
        let _ = self.messages.send(world.snapshot());
        Ok(())
    }

    /// L'état complet, puis tous les changements qui le suivent, sans trou.
    pub(crate) fn subscribe(&self) -> (Utf8Bytes, broadcast::Receiver<Utf8Bytes>) {
        let world = self.world();
        (world.snapshot(), self.messages.subscribe())
    }

    /// Enregistre un changement et le transmet aux interfaces.
    pub(crate) fn apply<N: SourceNetwork>(&self, update: Update<N>) {
        // Le verrou couvre l'envoi : l'ordre des messages est celui des changements.
        let mut world = self.world();
        let message = match update {
            Update::Online(online) => {
                if online {
                    world.offline.remove(&N::SOURCE);
                } else {
                    world.offline.insert(N::SOURCE);
                }
                encode(&Message::Offline { offline: &world.offline })
            }
            Update::Devices(devices) => {
                world.set_devices(N::SOURCE, devices);
                world.snapshot()
            }
            Update::Network(network) => network.keep(&mut world),
            Update::Event(event) => {
                match &event.kind {
                    EventKind::StateChanged(state) => {
                        world.states.entry(event.device.clone()).or_default().set(*state);
                    }
                    EventKind::ActionTriggered(action) => {
                        let last = LastAction { at_ms: event.at_ms, action: action.clone() };
                        world.actions.insert(event.device.clone(), last);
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
        let checked = {
            let world = self.world();
            let checked = match world.home.device(&device) {
                Some(known) => known.accepts(command).map_err(|error| error.to_string()),
                None => Err(format!("l'appareil {device} n'existe pas")),
            };
            checked.map(|()| world.sources.get(&device).copied())
        };
        let source = checked.map_err(|reason| rejected(&reason))?;
        let sent = match (&self.links, source) {
            (Links::Simulated(commands), _) => commands.send((device, command)).await.is_ok(),
            (Links::Real { zigbee: Some(zigbee), next, .. }, Some(Source::Zigbee)) => {
                zigbee.send(following(next), device, command).await.is_ok()
            }
            (Links::Real { matter: Some(matter), next, .. }, Some(Source::Matter)) => {
                matter.send(following(next), device, command).await.is_ok()
            }
            (Links::Real { .. }, _) => false,
        };
        if sent { Ok(()) } else { Err(rejected("le serveur s'arrête")) }
    }

    /// Le réseau Zigbee, si la maison en a un.
    pub(crate) fn zigbee(&self) -> Option<&Zigbee> {
        match &self.links {
            Links::Real { zigbee, .. } => zigbee.as_ref(),
            Links::Simulated(_) => None,
        }
    }

    /// Le réseau Matter, si la maison en a un.
    pub(crate) fn matter(&self) -> Option<&Matter> {
        match &self.links {
            Links::Real { matter, .. } => matter.as_ref(),
            Links::Simulated(_) => None,
        }
    }

    /// Les mesures actuelles à garder dans l'historique. Une valeur qui n'est
    /// plus à jour n'y entre pas.
    pub(crate) fn measures(&self) -> Vec<Measure> {
        let world = self.world();
        let present = world.states.iter().filter(|(id, _)| !world.unavailable.contains(*id));
        present
            .flat_map(|(id, states)| states.iter().map(move |state| (id, state)))
            .filter_map(|(id, state)| Some((id.clone(), state.capability(), measured(state)?)))
            .collect()
    }

    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl World {
    fn snapshot(&self) -> Utf8Bytes {
        encode(&Message::Snapshot {
            simulated: self.simulated,
            offline: &self.offline,
            revision: self.revision,
            home: &self.home,
            states: self.states.iter().map(|(id, states)| (id.as_str(), states.iter().collect())).collect(),
            unavailable: &self.unavailable,
            actions: &self.actions,
            network: self.network.as_ref().map(NetworkView::from),
            matter: self.matter.as_ref().map(MatterView::from),
        })
    }

    /// Remplace les appareils d'une source, sans toucher à ceux des autres.
    fn set_devices(&mut self, source: Source, devices: Vec<Device>) {
        let others = |device: &&Device| self.sources.get(&device.id).is_some_and(|&known| known != source);
        let mut all: Vec<_> = self.home.devices().filter(others).cloned().collect();
        self.sources.retain(|_, known| *known != source);
        self.sources.extend(devices.iter().map(|device| (device.id.clone(), source)));
        all.extend(devices);
        self.furnish(all);
    }

    /// Pose les appareils sur le plan. Ceux qui restent gardent leurs valeurs.
    fn furnish(&mut self, devices: Vec<Device>) {
        match self.plan.furnish(devices) {
            Ok(home) => self.home = home,
            Err(error) => tracing::error!(%error, "liste d'appareils refusée"),
        }
        self.states.retain(|id, _| self.home.device(id).is_some());
        self.unavailable.retain(|id| self.home.device(id).is_some());
        self.actions.retain(|id, _| self.home.device(id).is_some());
    }
}

/// Le numéro de la prochaine commande, commun à toutes les sources.
fn following(next: &AtomicU64) -> CommandId {
    CommandId(next.fetch_add(1, Ordering::Relaxed))
}

pub(crate) fn alive() -> Utf8Bytes {
    encode(&Message::Alive)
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
    use rusty_home_matter::Network as MatterNetwork;
    use rusty_home_model::{Capability, Floor, FloorId, Placement, Position, Rect, Room, RoomId};
    use rusty_home_zigbee::{Network, Update as Zigbee};
    use serde_json::{Value, json};

    use super::*;

    fn lamp(id: &str, name: &str) -> Device {
        let capabilities = BTreeSet::from([Capability::Power]);
        Device {
            id: DeviceId::new(id).unwrap(),
            name: name.into(),
            placement: None,
            capabilities,
            thermostat: None,
            actions: BTreeSet::new(),
        }
    }

    fn event(id: &str, kind: EventKind) -> Zigbee {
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
        (Hub::simulated(Arc::new(Store::open(":memory:".as_ref()).unwrap()), home, BTreeMap::new(), commands), received)
    }

    fn json(message: &Utf8Bytes) -> Value {
        serde_json::from_str(message).unwrap()
    }

    #[test]
    fn a_new_subscriber_gets_the_current_state() {
        let (hub, _commands) = hub();
        hub.apply(Zigbee::Online(true));
        hub.apply(event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(event("b", EventKind::AvailabilityChanged(false)));
        hub.apply(event("b", EventKind::ActionTriggered("single".into())));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["offline"], json!([]));
        assert_eq!(snapshot["states"], json!({"a": [{"capability": "power", "value": true}]}));
        assert_eq!(snapshot["unavailable"], json!(["b"]));
        assert_eq!(snapshot["actions"], json!({"b": {"at_ms": 1, "action": "single"}}));
    }

    #[test]
    fn only_current_measures_are_recorded() {
        let (hub, _commands) = hub();
        let warm = State::Temperature(rusty_home_model::Celsius::new(214).unwrap());
        hub.apply(event("a", EventKind::StateChanged(warm)));
        hub.apply(event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(event("b", EventKind::StateChanged(warm)));
        hub.apply(event("b", EventKind::AvailabilityChanged(false)));
        assert_eq!(hub.measures(), [(DeviceId::new("a").unwrap(), Capability::Temperature, 214)]);
        hub.apply(event("a", EventKind::AvailabilityChanged(false)));
        assert!(hub.measures().is_empty());
    }

    #[test]
    fn the_network_reaches_the_interfaces() {
        let (hub, _commands) = hub();
        assert_eq!(json(&hub.subscribe().0)["network"], Value::Null);
        let (_, mut messages) = hub.subscribe();
        let end = u64::try_from(now_s()).unwrap() * 1000 + 100_500;
        hub.apply(Update::Network(Network { open_until_ms: Some(end), ..Network::default() }));
        let message = json(&messages.try_recv().unwrap());
        assert_eq!(message["type"], "network");
        assert!((98..=100).contains(&message["network"]["open_s"].as_u64().unwrap()));
        hub.apply(Update::Network(Network { open_until_ms: Some(1), ..Network::default() }));
        assert_eq!(json(&hub.subscribe().0)["network"]["open_s"], Value::Null);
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
        hub.apply(Zigbee::Devices(vec![lamp("a", "Lustre"), lamp("c", "C")]));
        let snapshot = json(&hub.subscribe().0);
        let devices = &snapshot["home"]["devices"];
        assert_eq!(devices[0]["name"], "Lustre");
        assert_eq!(devices[0]["placement"]["room"], "salon");
        assert_eq!(devices[1]["id"], "c");
        assert_eq!(snapshot["states"].as_object().unwrap().len(), 1);
        assert_eq!(snapshot["home"]["floors"][0]["id"], "rdc");
    }

    #[test]
    fn each_source_keeps_its_own_devices() {
        let hub = Hub::real(Arc::new(Store::open(":memory:".as_ref()).unwrap()), None, None).unwrap();
        type Matter = Update<MatterNetwork>;
        let ids = || -> Vec<_> {
            let snapshot = json(&hub.subscribe().0);
            let devices = snapshot["home"]["devices"].as_array().unwrap().clone();
            devices.into_iter().map(|device| device["id"].as_str().unwrap().to_owned()).collect()
        };
        hub.apply(Matter::Devices(vec![lamp("m", "M")]));
        hub.apply(Zigbee::Devices(vec![lamp("a", "A"), lamp("b", "B")]));
        assert_eq!(ids(), ["a", "b", "m"]);
        hub.apply(Zigbee::Devices(vec![lamp("b", "B")]));
        assert_eq!(ids(), ["b", "m"]);
        hub.apply(Matter::Devices(Vec::new()));
        assert_eq!(ids(), ["b"]);

        hub.apply(Matter::Online(false));
        assert_eq!(json(&hub.subscribe().0)["offline"], json!(["matter"]));
        hub.apply(Matter::Online(true));
        hub.apply(Matter::Network(MatterNetwork { bluetooth: true, nodes: Vec::new() }));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["offline"], json!([]));
        assert_eq!(snapshot["matter"], json!({"bluetooth": true, "nodes": []}));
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

    fn plan(room: &str, placed: &str) -> Plan {
        serde_json::from_value(json!({
            "floors": [{"id": "rdc", "name": "Rez-de-chaussée", "width": 500, "length": 500, "rooms": [
                {"id": room, "name": room, "area": {"x": 0, "y": 0, "width": 200, "length": 200}}
            ]}],
            "placements": {placed: {"room": room, "position": {"x": 10, "y": 20}}}
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn the_plan_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("rusty-home-{}-plan.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), None, None).unwrap();
        let hub = open();
        hub.set_plan(0, plan("bureau", "a")).await.unwrap();
        drop(hub);

        let hub = open();
        // Un plan modifié avant l'arrivée des appareils ne perd pas leur place.
        hub.set_plan(1, plan("bureau", "autre")).await.unwrap();
        hub.apply(Zigbee::Devices(vec![lamp("a", "A")]));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["revision"], 2);
        assert_eq!(snapshot["home"]["devices"][0]["placement"]["room"], "bureau");
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn an_outdated_plan_is_refused() {
        let (hub, _commands) = hub();
        let (_, mut messages) = hub.subscribe();
        hub.set_plan(0, plan("bureau", "b")).await.unwrap();
        let snapshot = json(&messages.try_recv().unwrap());
        assert_eq!(snapshot["home"]["devices"][0]["placement"], Value::Null);
        assert_eq!(snapshot["home"]["devices"][1]["placement"]["room"], "bureau");
        assert!(matches!(hub.set_plan(0, plan("cave", "b")).await, Err(PlanRefused::Outdated)));
    }
}
