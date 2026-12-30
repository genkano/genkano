//! L'état de la maison en mémoire, partagé avec toutes les interfaces.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::ws::Utf8Bytes;
use rusty_home_automation::{AutomationId, Calendar, Engine, House, Origin, Place, Scene, SceneId};
use rusty_home_extension::ExtensionId;
use rusty_home_link::{Network, Node, Update};
use rusty_home_matter::Matter;
use rusty_home_model::{
    Capability, Command, CommandId, CommandStatus, Device, DeviceId, DeviceStates, Event, EventKind, Home, Plan, State,
    Theme,
};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

use crate::automations::{Automations, Orders, Shelf};
use crate::extensions::{Carried, Extensions, Site};
use crate::history::{Measure, measured, now_s};
use crate::store::{Store, StoreError};

/// Messages gardés pour une interface lente. Au-delà, elle reçoit l'état complet.
const BACKLOG: usize = 1024;

/// Ce qui relie des appareils.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    /// L'extension livrée.
    Zigbee,
    Matter,
    Extension(ExtensionId),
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
        theme: Theme,
        cards: &'a [Carried],
    },
    Theme {
        theme: Theme,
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
    /// Toutes les cartes des extensions.
    Cards {
        cards: &'a [Carried],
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

impl<'a> From<&'a Network> for NetworkView<'a> {
    fn from(network: &'a Network) -> Self {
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
    network: Option<Network>,
    matter: Option<rusty_home_matter::Network>,
    pub(crate) scenes: BTreeMap<SceneId, Scene>,
    pub(crate) place: Option<Place>,
    theme: Theme,
    /// Ce que montrent les extensions.
    cards: Vec<Carried>,
    /// Quelqu'un est à la maison, ou `None` sans aucun compte.
    pub(crate) occupied: Option<bool>,
    pub(crate) engine: Engine,
    /// Les commandes d'automatisations dont le résultat est attendu.
    asked: BTreeMap<CommandId, (AutomationId, Origin)>,
}

impl House for World {
    fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
        self.states.get(device)?.get(capability)
    }

    fn available(&self, device: &DeviceId) -> Option<bool> {
        self.home.device(device).map(|_| !self.unavailable.contains(device))
    }

    fn occupied(&self) -> Option<bool> {
        self.occupied
    }

    fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.get(&id)
    }
}

/// Le réseau d'une [`Source`], gardé dans l'état de la maison.
pub(crate) trait SourceNetwork {
    /// Garde ce réseau et rend le message qui l'annonce, si l'interface le montre.
    fn keep(self, source: &Source, world: &mut World) -> Option<Utf8Bytes>;
}

impl SourceNetwork for Network {
    fn keep(self, source: &Source, world: &mut World) -> Option<Utf8Bytes> {
        if *source != Source::Zigbee {
            return None;
        }
        let network = world.network.insert(self);
        Some(encode(&Message::Network { network: Some((&*network).into()) }))
    }
}

impl SourceNetwork for rusty_home_matter::Network {
    fn keep(self, _: &Source, world: &mut World) -> Option<Utf8Bytes> {
        let network = world.matter.insert(self);
        Some(encode(&Message::Matter { matter: Some((&*network).into()) }))
    }
}

/// Où partent les commandes.
enum Links {
    Simulated(mpsc::Sender<(DeviceId, Command)>),
    /// Les autres appareils viennent d'extensions.
    Real {
        matter: Option<Matter>,
        next: AtomicU64,
    },
}

/// L'état de la maison et ses abonnés.
pub struct Hub {
    world: Mutex<World>,
    messages: broadcast::Sender<Utf8Bytes>,
    links: Links,
    /// En mémoire seulement pour une maison simulée.
    store: Arc<Store>,
    pub(crate) automations: Automations,
    pub(crate) extensions: Extensions,
    /// Un seul changement du plan ou des automatisations s'enregistre à la fois.
    pub(crate) saving: tokio::sync::Mutex<()>,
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
    ) -> Result<(Self, Orders), StoreError> {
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
            scenes: BTreeMap::new(),
            place: None,
            theme: Theme::default(),
            cards: Vec::new(),
            occupied: Some(true),
            engine: Engine::default(),
            asked: BTreeMap::new(),
        };
        Self::new(world, Links::Simulated(commands), store, Site::default())
    }

    /// Une maison réelle, avec son plan enregistré. Les appareils arrivent ensuite.
    pub(crate) fn real(store: Arc<Store>, matter: Option<Matter>, site: Site) -> Result<(Self, Orders), StoreError> {
        let (revision, plan) = store.plan()?.unwrap_or_default();
        let zigbee = site.broker.is_some();
        let used = [(Source::Zigbee, zigbee), (Source::Matter, matter.is_some())];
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
            network: zigbee.then(Default::default),
            matter: matter.is_some().then(Default::default),
            scenes: BTreeMap::new(),
            place: None,
            theme: Theme::default(),
            cards: Vec::new(),
            occupied: store.occupied()?,
            engine: Engine::default(),
            asked: BTreeMap::new(),
        };
        world.furnish(Vec::new());
        Self::new(world, Links::Real { matter, next: AtomicU64::new(1) }, store, site)
    }

    fn new(mut world: World, links: Links, store: Arc<Store>, site: Site) -> Result<(Self, Orders), StoreError> {
        let (automations, orders) = Automations::new();
        let now = automations.now();
        world.scenes = store.shelf(Shelf::Scenes)?.into_iter().map(|(id, scene)| (SceneId(id), scene)).collect();
        world.place = store.place()?;
        world.theme = store.theme()?;
        world.engine.set_calendar(world.place.as_ref().map_or_else(Calendar::system, Calendar::from), now);
        for (id, automation) in store.shelf(Shelf::Automations)? {
            world.with_engine(|engine, world| engine.set(AutomationId(id), automation, now, world));
        }
        for (id, pending) in store.pending()? {
            world.engine.restore(id, pending, now);
        }
        if world.offline.is_empty() {
            world.engine.ready(now);
        }
        automations.follow(Vec::new(), &world.engine);
        let messages = broadcast::channel(BACKLOG).0;
        let saving = tokio::sync::Mutex::new(());
        Ok((
            Self {
                world: Mutex::new(world),
                messages,
                links,
                store,
                automations,
                extensions: Extensions::new(site),
                saving,
            },
            orders,
        ))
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

    /// Change l'apparence de tous les écrans.
    pub(crate) async fn set_theme(&self, theme: Theme) -> Result<(), StoreError> {
        let _saving = self.saving.lock().await;
        self.store.save_theme(theme).await?;
        let mut world = self.world();
        world.theme = theme;
        let _ = self.messages.send(encode(&Message::Theme { theme }));
        Ok(())
    }

    /// Montre les cartes des extensions sur tous les écrans.
    pub(crate) fn show(&self, cards: Vec<Carried>) {
        let mut world = self.world();
        if world.cards != cards {
            let _ = self.messages.send(encode(&Message::Cards { cards: &cards }));
            world.cards = cards;
        }
    }

    /// L'état complet, puis tous les changements qui le suivent, sans trou.
    pub(crate) fn subscribe(&self) -> (Utf8Bytes, broadcast::Receiver<Utf8Bytes>) {
        let world = self.world();
        (world.snapshot(), self.messages.subscribe())
    }

    /// Enregistre un changement et le transmet aux interfaces.
    pub(crate) fn apply<N: SourceNetwork>(&self, source: &Source, update: Update<N>) {
        // Le verrou couvre l'envoi : l'ordre des messages est celui des changements.
        let mut world = self.world();
        let mut effects = Vec::new();
        let message = match update {
            Update::Online(online) => {
                if matches!(source, Source::Extension(_)) {
                    // Ses appareils disent déjà eux-mêmes s'ils sont joignables.
                    return;
                }
                if online {
                    world.offline.remove(source);
                    if world.offline.is_empty() {
                        world.engine.ready(self.automations.now());
                    }
                } else {
                    world.offline.insert(source.clone());
                }
                encode(&Message::Offline { offline: &world.offline })
            }
            Update::Devices(devices) => {
                world.set_devices(source, devices);
                world.snapshot()
            }
            Update::Network(network) => match network.keep(source, &mut world) {
                Some(message) => message,
                None => return,
            },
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
                    EventKind::CommandUpdated { id, status: CommandStatus::Failed { reason } } => {
                        if let Some((automation, origin)) = world.asked.remove(id) {
                            world.engine.failed(automation, origin, event.device.clone(), reason.clone());
                        }
                    }
                    EventKind::CommandUpdated { id, status: CommandStatus::Confirmed } => {
                        world.asked.remove(id);
                    }
                    EventKind::CommandUpdated { .. } => {}
                }
                self.extensions.notify(&event);
                effects = world.with_engine(|engine, world| engine.event(&event, self.automations.now(), world));
                encode(&Message::Event { event: &event })
            }
        };
        // Une erreur veut dire qu'aucune interface n'est ouverte.
        let _ = self.messages.send(message);
        self.automations.follow(effects, &world.engine);
    }

    /// Une extension commence ou cesse d'apporter des appareils.
    pub(crate) fn supplied(&self, source: &Source, running: bool) {
        let mut world = self.world();
        let zigbee = *source == Source::Zigbee;
        // Rien à montrer : elle n'apporte encore rien, ou n'a jamais rien apporté.
        if !zigbee && (running || !world.sources.values().any(|known| known == source)) {
            return;
        }
        if running {
            world.offline.insert(Source::Zigbee);
            world.network.get_or_insert_default();
        } else {
            world.set_devices(source, Vec::new());
            world.offline.remove(source);
            if zigbee {
                world.network = None;
            }
            if world.offline.is_empty() {
                world.engine.ready(self.automations.now());
            }
        }
        let _ = self.messages.send(world.snapshot());
        self.automations.follow(Vec::new(), &world.engine);
    }

    /// Transmet une commande à l'appareil, ou explique le refus.
    ///
    /// `asker` est l'action d'automatisation qui la demande : un échec s'ajoute à sa trace.
    pub(crate) async fn command(
        &self,
        device: DeviceId,
        command: Command,
        asker: Option<(AutomationId, Origin)>,
    ) -> Result<(), String> {
        let checked = {
            let world = self.world();
            world.accepts(&device, command).map(|()| world.sources.get(&device).cloned())
        };
        let source = checked?;
        let numbered = |next| {
            let id = following(next);
            // Avant l'envoi : la réponse peut revenir très vite.
            if let Some(asker) = asker {
                self.world().asked.insert(id, asker);
            }
            id
        };
        let sent = match (&self.links, source) {
            (Links::Simulated(commands), _) => commands.send((device, command)).await.is_ok(),
            (Links::Real { matter: Some(matter), next }, Some(Source::Matter)) => {
                matter.send(numbered(next), device, command).await.is_ok()
            }
            (Links::Real { next, .. }, Some(source)) => match self.extensions.courier(&source) {
                Some(courier) => courier.send(numbered(next), device, command).await.is_ok(),
                None => false,
            },
            (Links::Real { .. }, None) => false,
        };
        if sent { Ok(()) } else { Err("le serveur s'arrête".into()) }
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

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl World {
    /// Prête la maison au moteur, qui en fait lui-même partie.
    pub(crate) fn with_engine<T>(&mut self, work: impl FnOnce(&mut Engine, &Self) -> T) -> T {
        let mut engine = std::mem::take(&mut self.engine);
        let result = work(&mut engine, self);
        self.engine = engine;
        result
    }

    /// Vérifie qu'un appareil sait exécuter une commande, ou explique le refus.
    pub(crate) fn accepts(&self, device: &DeviceId, command: Command) -> Result<(), String> {
        match self.home.device(device) {
            Some(known) => known.accepts(command).map_err(|error| error.to_string()),
            None => Err(format!("l'appareil {device} n'existe pas")),
        }
    }

    pub(crate) fn home(&self) -> &Home {
        &self.home
    }

    pub(crate) fn states(&self, device: &DeviceId) -> Option<&DeviceStates> {
        self.states.get(device)
    }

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
            theme: self.theme,
            cards: &self.cards,
        })
    }

    /// Remplace les appareils d'une source, sans toucher à ceux des autres.
    fn set_devices(&mut self, source: &Source, mut devices: Vec<Device>) {
        let others = |device: &&Device| self.sources.get(&device.id).is_some_and(|known| known != source);
        let mut all: Vec<_> = self.home.devices().filter(others).cloned().collect();
        self.sources.retain(|_, known| known != source);
        // Le premier arrivé garde l'identifiant.
        devices.retain(|device| !self.sources.contains_key(&device.id));
        self.sources.extend(devices.iter().map(|device| (device.id.clone(), source.clone())));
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

    type Zigbee = Update<Network>;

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
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        (Hub::simulated(store, home, BTreeMap::new(), commands).unwrap().0, received)
    }

    fn json(message: &Utf8Bytes) -> Value {
        serde_json::from_str(message).unwrap()
    }

    #[test]
    fn a_new_subscriber_gets_the_current_state() {
        let (hub, _commands) = hub();
        hub.apply(&Source::Zigbee, Zigbee::Online(true));
        hub.apply(&Source::Zigbee, event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(&Source::Zigbee, event("b", EventKind::AvailabilityChanged(false)));
        hub.apply(&Source::Zigbee, event("b", EventKind::ActionTriggered("single".into())));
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
        hub.apply(&Source::Zigbee, event("a", EventKind::StateChanged(warm)));
        hub.apply(&Source::Zigbee, event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(&Source::Zigbee, event("b", EventKind::StateChanged(warm)));
        hub.apply(&Source::Zigbee, event("b", EventKind::AvailabilityChanged(false)));
        assert_eq!(hub.measures(), [(DeviceId::new("a").unwrap(), Capability::Temperature, 214)]);
        hub.apply(&Source::Zigbee, event("a", EventKind::AvailabilityChanged(false)));
        assert!(hub.measures().is_empty());
    }

    #[test]
    fn the_network_reaches_the_interfaces() {
        let (hub, _commands) = hub();
        assert_eq!(json(&hub.subscribe().0)["network"], Value::Null);
        let (_, mut messages) = hub.subscribe();
        let end = u64::try_from(now_s()).unwrap() * 1000 + 100_500;
        hub.apply(&Source::Zigbee, Update::Network(Network { open_until_ms: Some(end), ..Network::default() }));
        let message = json(&messages.try_recv().unwrap());
        assert_eq!(message["type"], "network");
        assert!((98..=100).contains(&message["network"]["open_s"].as_u64().unwrap()));
        hub.apply(&Source::Zigbee, Update::Network(Network { open_until_ms: Some(1), ..Network::default() }));
        assert_eq!(json(&hub.subscribe().0)["network"]["open_s"], Value::Null);
    }

    #[test]
    fn changes_reach_the_subscribers() {
        let (hub, _commands) = hub();
        let (_, mut messages) = hub.subscribe();
        hub.apply(&Source::Zigbee, event("a", EventKind::StateChanged(State::Power(true))));
        let message = json(&messages.try_recv().unwrap());
        assert_eq!(message["type"], "event");
        assert_eq!(message["event"]["data"], json!({"capability": "power", "value": true}));
    }

    #[test]
    fn devices_keep_their_place_when_the_list_changes() {
        let (hub, _commands) = hub();
        hub.apply(&Source::Zigbee, event("a", EventKind::StateChanged(State::Power(true))));
        hub.apply(&Source::Zigbee, event("b", EventKind::StateChanged(State::Power(true))));
        hub.apply(&Source::Zigbee, Zigbee::Devices(vec![lamp("a", "Lustre"), lamp("c", "C")]));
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
        let hub = Hub::real(Arc::new(Store::open(":memory:".as_ref()).unwrap()), None, Site::default()).unwrap().0;
        type Matter = Update<MatterNetwork>;
        let ids = || -> Vec<_> {
            let snapshot = json(&hub.subscribe().0);
            let devices = snapshot["home"]["devices"].as_array().unwrap().clone();
            devices.into_iter().map(|device| device["id"].as_str().unwrap().to_owned()).collect()
        };
        hub.apply(&Source::Matter, Matter::Devices(vec![lamp("m", "M")]));
        hub.apply(&Source::Zigbee, Zigbee::Devices(vec![lamp("a", "A"), lamp("b", "B")]));
        assert_eq!(ids(), ["a", "b", "m"]);
        hub.apply(&Source::Zigbee, Zigbee::Devices(vec![lamp("b", "B")]));
        assert_eq!(ids(), ["b", "m"]);
        hub.apply(&Source::Matter, Matter::Devices(Vec::new()));
        assert_eq!(ids(), ["b"]);

        hub.apply(&Source::Matter, Matter::Online(false));
        assert_eq!(json(&hub.subscribe().0)["offline"], json!(["matter"]));
        hub.apply(&Source::Matter, Matter::Online(true));
        hub.apply(&Source::Matter, Matter::Network(MatterNetwork { bluetooth: true, nodes: Vec::new() }));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["offline"], json!([]));
        assert_eq!(snapshot["matter"], json!({"bluetooth": true, "nodes": []}));
    }

    #[tokio::test]
    async fn impossible_commands_are_refused() {
        let (hub, mut commands) = hub();
        let id = |id| DeviceId::new(id).unwrap();
        hub.command(id("a"), Command::SetPower(true), None).await.unwrap();
        assert_eq!(commands.try_recv().unwrap(), (id("a"), Command::SetPower(true)));
        assert!(hub.command(id("a"), Command::SetLock(true), None).await.is_err());
        assert!(hub.command(id("z"), Command::SetPower(true), None).await.is_err());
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
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), None, Site::default()).unwrap().0;
        let hub = open();
        hub.set_plan(0, plan("bureau", "a")).await.unwrap();
        drop(hub);

        let hub = open();
        // Un plan modifié avant l'arrivée des appareils ne perd pas leur place.
        hub.set_plan(1, plan("bureau", "autre")).await.unwrap();
        hub.apply(&Source::Zigbee, Zigbee::Devices(vec![lamp("a", "A")]));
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
