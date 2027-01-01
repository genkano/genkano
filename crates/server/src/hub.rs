//! L'état de la maison en mémoire, partagé avec toutes les interfaces.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::ws::Utf8Bytes;
use genkano_automation::{Automation, AutomationId, Known, News, Origin, Pending, Place, Scene, SceneId, Surroundings};
use genkano_extension::{ExtensionId, Translations};
use genkano_link::{Maps, Mark, Network, Node, Panels, Progress, Reading, Update, settable};
use genkano_model::{
    Command, CommandId, CommandStatus, Device, DeviceId, DeviceStates, Event, EventKind, Home, Plan, State, Theme,
};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

use crate::automations::{Automations, Feed, Orders, Shelf, system_zone};
use crate::details::Details;
use crate::extensions::{Carried, CarriedScreen, Extensions, Site};
use crate::history::{Sample, measured, now_s};
use crate::store::{Store, StoreError};

/// Messages gardés pour une interface lente. Au-delà, elle reçoit l'état complet.
const BACKLOG: usize = 1024;

/// Ce qui relie des appareils.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    /// Les trois extensions livrées.
    Zigbee,
    Matter,
    Esphome,
    Extension(ExtensionId),
}

/// Un message pour l'interface.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[expect(clippy::large_enum_variant, reason = "un message ne vit que le temps d'être écrit")]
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
        #[serde(flatten)]
        unseen: &'a Unseen,
        /// Les appareils à voir en direct.
        cameras: &'a BTreeSet<DeviceId>,
        /// Les réglages décrits par les extensions, et leur valeur.
        controls: &'a Panels,
        /// Les plans dessinés par les extensions, par appareil.
        maps: &'a Maps,
        /// Le dernier appui sur les boutons de chaque appareil.
        actions: &'a BTreeMap<DeviceId, LastAction>,
        /// Absent si la maison n'utilise pas Zigbee.
        network: Option<NetworkView<'a>>,
        /// Absent si la maison n'utilise pas Matter.
        matter: Option<MatterView<'a>>,
        /// Absent si la maison ne peut pas utiliser ESPHome.
        esphome: Option<EsphomeView<'a>>,
        /// Les extensions qui relient des appareils du réseau de la maison.
        linked: Vec<LinkedView<'a>>,
        theme: Theme,
        cards: &'a [Carried],
        screens: &'a [CarriedScreen],
        automated: bool,
        /// Change avec les traductions des extensions. Zéro : il n'y en a pas.
        phrases: u64,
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
    Esphome {
        esphome: Option<EsphomeView<'a>>,
    },
    Linked {
        linked: Vec<LinkedView<'a>>,
    },
    /// Tous les appareils que les écrans ne montrent pas.
    Hidden {
        hidden: &'a BTreeSet<DeviceId>,
    },
    /// Toutes les informations que les écrans ne montrent pas.
    Concealed {
        concealed: &'a BTreeMap<DeviceId, Details>,
    },
    /// Toutes les caméras de la maison.
    Cameras {
        cameras: &'a BTreeSet<DeviceId>,
    },
    /// Tous les réglages décrits par les extensions.
    Controls {
        controls: &'a Panels,
    },
    /// La valeur d'un de ces réglages.
    Reading {
        device: &'a DeviceId,
        control: &'a str,
        value: Option<&'a Reading>,
    },
    /// Tous les plans dessinés par les extensions.
    Maps {
        maps: &'a Maps,
    },
    /// Les repères d'un de ces plans ont bougé.
    Marks {
        device: &'a DeviceId,
        marks: &'a [Mark],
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
    /// Tous les écrans des extensions.
    Screens {
        screens: &'a [CarriedScreen],
    },
    /// Une extension exécute les automatisations, ou plus aucune.
    Automated {
        automated: bool,
    },
    /// Les traductions des extensions ont changé : elles se relisent à part, car bien des
    /// écrans n'en ont pas besoin.
    Phrases {
        phrases: u64,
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

/// Les appareils ESPHome pour l'interface.
#[derive(Serialize)]
struct EsphomeView<'a> {
    nodes: &'a [Node],
}

/// Comment une extension relie ses appareils.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Way {
    /// Ils demandent un accord sur leur écran, au lieu d'un code.
    pub(crate) consent: bool,
    /// Un relais Bluetooth les joint, au lieu du réseau.
    pub(crate) bluetooth: bool,
}

/// Une extension qui relie des appareils du réseau, et ces appareils.
struct Linked {
    name: String,
    way: Way,
    nodes: Vec<Node>,
}

/// Une extension et ses appareils pour l'interface.
#[derive(Serialize)]
struct LinkedView<'a> {
    extension: &'a ExtensionId,
    name: &'a str,
    /// Ces appareils demandent un accord sur leur écran, au lieu d'un code.
    consent: bool,
    /// Un relais Bluetooth les joint, au lieu du réseau. Tu si ce n'est pas le cas.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    bluetooth: bool,
    nodes: &'a [Node],
}

fn linked_views(linked: &BTreeMap<ExtensionId, Linked>) -> Vec<LinkedView<'_>> {
    let mut views = Vec::new();
    for (extension, Linked { name, way: Way { consent, bluetooth }, nodes }) in linked {
        views.push(LinkedView { extension, name, consent: *consent, bluetooth: *bluetooth, nodes });
    }
    views
}

impl<'a> From<&'a Network> for EsphomeView<'a> {
    fn from(network: &'a Network) -> Self {
        Self { nodes: &network.nodes }
    }
}

impl<'a> From<&'a Network> for MatterView<'a> {
    fn from(network: &'a Network) -> Self {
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

/// Ce que les écrans ne montrent pas, choisi par un administrateur. Un appareil absent
/// le retrouve à son retour.
#[derive(Default, Serialize)]
struct Unseen {
    /// Des appareils entiers.
    hidden: BTreeSet<DeviceId>,
    /// Des informations, par appareil.
    concealed: BTreeMap<DeviceId, Details>,
}

pub(crate) struct World {
    simulated: bool,
    offline: BTreeSet<Source>,
    revision: u32,
    plan: Plan,
    home: Home,
    states: BTreeMap<DeviceId, DeviceStates>,
    unavailable: BTreeSet<DeviceId>,
    unseen: Unseen,
    cameras: BTreeSet<DeviceId>,
    controls: Panels,
    maps: Maps,
    actions: BTreeMap<DeviceId, LastAction>,
    /// D'où vient chaque appareil. Vide pour une maison simulée.
    sources: BTreeMap<DeviceId, Source>,
    network: Option<Network>,
    matter: Option<Network>,
    esphome: Option<Network>,
    linked: BTreeMap<ExtensionId, Linked>,
    pub(crate) scenes: BTreeMap<SceneId, Scene>,
    pub(crate) place: Option<Place>,
    theme: Theme,
    /// Ce que montrent les extensions.
    cards: Vec<Carried>,
    screens: Vec<CarriedScreen>,
    /// Leurs textes dans d'autres langues, et le nombre de changements.
    phrases: (u64, Arc<Translations>),
    /// Quelqu'un est à la maison, ou `None` sans aucun compte.
    pub(crate) occupied: Option<bool>,
    /// Exécutées par une extension, qui suit la maison par `feed`.
    pub(crate) automations: BTreeMap<AutomationId, Automation>,
    /// Ce qu'elles ont en cours.
    pub(crate) pending: BTreeMap<AutomationId, Pending>,
    pub(crate) feed: Feed,
    /// Une extension exécute les automatisations.
    automated: bool,
    /// Les commandes d'automatisations dont le résultat est attendu.
    pub(crate) asked: BTreeMap<CommandId, (AutomationId, Origin)>,
}

/// Où partent les commandes.
enum Links {
    Simulated(mpsc::Sender<(DeviceId, Command)>),
    /// Vers les extensions qui apportent les appareils. Garde le prochain numéro.
    Real(AtomicU64),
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

/// Le choix des appareils à montrer n'a pas été enregistré.
#[derive(Debug, thiserror::Error)]
pub(crate) enum HideRefused {
    #[error("L'appareil {0} n'existe pas.")]
    Unknown(DeviceId),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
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
        site: Site,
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
            unseen: Unseen::default(),
            cameras: BTreeSet::new(),
            controls: Panels::new(),
            maps: Maps::new(),
            actions: BTreeMap::new(),
            sources: BTreeMap::new(),
            network: None,
            matter: None,
            esphome: None,
            linked: BTreeMap::new(),
            scenes: BTreeMap::new(),
            place: None,
            theme: Theme::default(),
            cards: Vec::new(),
            screens: Vec::new(),
            phrases: Default::default(),
            occupied: Some(true),
            automations: BTreeMap::new(),
            pending: BTreeMap::new(),
            feed: Feed::default(),
            automated: false,
            asked: BTreeMap::new(),
        };
        Self::new(world, Links::Simulated(commands), store, site)
    }

    /// Une maison réelle, avec son plan enregistré. Les appareils arrivent ensuite.
    pub(crate) fn real(store: Arc<Store>, site: Site) -> Result<(Self, Orders), StoreError> {
        let (revision, plan) = store.plan()?.unwrap_or_default();
        let (zigbee, matter) = (site.broker.is_some(), site.matter.is_some());
        let esphome = !store.esphome()?.is_empty();
        let used = [(Source::Zigbee, zigbee), (Source::Matter, matter), (Source::Esphome, esphome)];
        let mut world = World {
            simulated: false,
            offline: used.into_iter().filter_map(|(source, used)| used.then_some(source)).collect(),
            revision,
            plan,
            home: Home::default(),
            states: BTreeMap::new(),
            unavailable: BTreeSet::new(),
            unseen: Unseen::default(),
            cameras: BTreeSet::new(),
            controls: Panels::new(),
            maps: Maps::new(),
            actions: BTreeMap::new(),
            sources: BTreeMap::new(),
            network: zigbee.then(Default::default),
            matter: matter.then(Default::default),
            // Vide tant qu'aucun appareil n'est ajouté.
            esphome: Some(Network::default()),
            linked: BTreeMap::new(),
            scenes: BTreeMap::new(),
            place: None,
            theme: Theme::default(),
            cards: Vec::new(),
            screens: Vec::new(),
            phrases: Default::default(),
            occupied: store.occupied()?,
            automations: BTreeMap::new(),
            pending: BTreeMap::new(),
            feed: Feed::default(),
            automated: false,
            asked: BTreeMap::new(),
        };
        world.furnish(Vec::new());
        Self::new(world, Links::Real(AtomicU64::new(1)), store, site)
    }

    fn new(mut world: World, links: Links, store: Arc<Store>, site: Site) -> Result<(Self, Orders), StoreError> {
        let (automations, orders) = Automations::new();
        world.scenes = store.shelf(Shelf::Scenes)?.into_iter().map(|(id, scene)| (SceneId(id), scene)).collect();
        world.place = store.place()?;
        world.theme = store.theme()?;
        world.unseen = Unseen { hidden: store.hidden()?, concealed: store.concealed()? };
        world.automations = store
            .shelf(Shelf::Automations)?
            .into_iter()
            .map(|(id, automation)| (AutomationId(id), automation))
            .collect();
        world.pending = store.pending()?;
        let boards = store.esphome()?;
        let messages = broadcast::channel(BACKLOG).0;
        let saving = tokio::sync::Mutex::new(());
        Ok((
            Self {
                world: Mutex::new(world),
                messages,
                links,
                store,
                automations,
                extensions: Extensions::new(site, boards),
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

    /// Masque des appareils sur tous les écrans, ou les montre de nouveau. Rien d'autre ne
    /// change pour eux : les automatisations les suivent et les commandent toujours.
    pub(crate) async fn set_hidden(&self, devices: Vec<DeviceId>, hidden: bool) -> Result<(), HideRefused> {
        let _saving = self.saving.lock().await;
        if hidden {
            let world = self.world();
            if let Some(unknown) = devices.iter().find(|device| world.home.device(device).is_none()) {
                return Err(HideRefused::Unknown(unknown.clone()));
            }
        }
        self.store.save_hidden(devices.clone(), hidden).await?;
        let mut world = self.world();
        if hidden {
            world.unseen.hidden.extend(devices);
        } else {
            world.unseen.hidden.retain(|device| !devices.contains(device));
        }
        let _ = self.messages.send(encode(&Message::Hidden { hidden: &world.unseen.hidden }));
        Ok(())
    }

    /// Choisit les informations d'un appareil que les écrans ne montrent pas.
    pub(crate) async fn conceal(&self, device: DeviceId, details: Details) -> Result<(), HideRefused> {
        let _saving = self.saving.lock().await;
        if self.world().home.device(&device).is_none() {
            return Err(HideRefused::Unknown(device));
        }
        self.store.save_concealed(device.clone(), &details).await?;
        let mut world = self.world();
        if details.is_empty() {
            world.unseen.concealed.remove(&device);
        } else {
            world.unseen.concealed.insert(device, details);
        }
        let _ = self.messages.send(encode(&Message::Concealed { concealed: &world.unseen.concealed }));
        Ok(())
    }

    /// Annonce les cartes et les écrans des extensions, et si l'une exécute les automatisations.
    pub(crate) fn show(&self, cards: Vec<Carried>, screens: Vec<CarriedScreen>, automated: bool) {
        let mut world = self.world();
        if world.automated != automated {
            let _ = self.messages.send(encode(&Message::Automated { automated }));
            world.automated = automated;
        }
        if world.cards != cards {
            let _ = self.messages.send(encode(&Message::Cards { cards: &cards }));
            world.cards = cards;
        }
        if world.screens != screens {
            let _ = self.messages.send(encode(&Message::Screens { screens: &screens }));
            world.screens = screens;
        }
    }

    /// Retient les traductions des extensions, et annonce un changement.
    pub(crate) fn translate(&self, translations: Translations) {
        let mut world = self.world();
        if *world.phrases.1 != translations {
            let phrases = world.phrases.0 + 1;
            world.phrases = (phrases, Arc::new(translations));
            let _ = self.messages.send(encode(&Message::Phrases { phrases }));
        }
    }

    /// Les textes des extensions dans d'autres langues.
    pub(crate) fn translations(&self) -> Arc<Translations> {
        Arc::clone(&self.world().phrases.1)
    }

    /// L'état complet, puis tous les changements qui le suivent, sans trou.
    pub(crate) fn subscribe(&self) -> (Utf8Bytes, broadcast::Receiver<Utf8Bytes>) {
        let world = self.world();
        (world.snapshot(), self.messages.subscribe())
    }

    /// Enregistre un changement et le transmet aux interfaces.
    pub(crate) fn apply(&self, source: &Source, update: Update) {
        // Le verrou couvre l'envoi : l'ordre des messages est celui des changements.
        let mut world = self.world();
        let message = match update {
            Update::Online(online) => {
                if matches!(source, Source::Extension(_)) {
                    // Ses appareils disent déjà eux-mêmes s'ils sont joignables.
                    return;
                }
                if online {
                    world.offline.remove(source);
                    if world.offline.is_empty() {
                        self.automations.tell(&mut world, News::Ready);
                    }
                } else {
                    world.offline.insert(source.clone());
                }
                encode(&Message::Offline { offline: &world.offline })
            }
            Update::Devices(devices) => {
                world.set_devices(source, devices);
                let known = world.known();
                self.automations.tell(&mut world, News::Devices(known));
                world.snapshot()
            }
            Update::Cameras(cameras) => {
                let World { cameras: all, sources, .. } = &mut *world;
                let own = |device: &DeviceId| sources.get(device) == Some(source);
                let before = all.clone();
                all.retain(|device| !own(device));
                all.extend(cameras.into_iter().filter(own));
                if *all == before {
                    return;
                }
                encode(&Message::Cameras { cameras: all })
            }
            Update::Controls(controls) => {
                let World { controls: all, sources, .. } = &mut *world;
                let own = |device: &DeviceId| sources.get(device) == Some(source);
                let before = all.clone();
                all.retain(|device, _| !own(device));
                all.extend(controls.into_iter().filter(|(device, _)| own(device)));
                if *all == before {
                    return;
                }
                encode(&Message::Controls { controls: all })
            }
            Update::Reading { device, control, value } => {
                let World { controls, sources, .. } = &mut *world;
                if sources.get(&device) != Some(source) {
                    return;
                }
                let known = controls.get_mut(&device).and_then(|all| all.iter_mut().find(|one| one.id() == control));
                if !known.is_some_and(|known| known.report(value.clone())) {
                    return;
                }
                encode(&Message::Reading { device: &device, control: &control, value: value.as_ref() })
            }
            Update::Maps(maps) => {
                let World { maps: all, sources, .. } = &mut *world;
                let own = |device: &DeviceId| sources.get(device) == Some(source);
                let before = all.clone();
                all.retain(|device, _| !own(device));
                all.extend(maps.into_iter().filter(|(device, _)| own(device)));
                if *all == before {
                    return;
                }
                encode(&Message::Maps { maps: all })
            }
            Update::Marks { device, marks } => {
                let World { maps, sources, .. } = &mut *world;
                if sources.get(&device) != Some(source) {
                    return;
                }
                let Some(map) = maps.get_mut(&device) else { return };
                if !map.place(marks) {
                    return;
                }
                encode(&Message::Marks { device: &device, marks: map.marks() })
            }
            Update::Network(network) => match source {
                Source::Zigbee => {
                    let network = world.network.insert(network);
                    encode(&Message::Network { network: Some((&*network).into()) })
                }
                Source::Matter => {
                    let network = world.matter.insert(network);
                    encode(&Message::Matter { matter: Some((&*network).into()) })
                }
                Source::Esphome => {
                    let network = world.esphome.insert(network);
                    encode(&Message::Esphome { esphome: Some((&*network).into()) })
                }
                Source::Extension(id) => {
                    // L'interface ne montre que celui des appareils ajoutés un par un.
                    let Some(linked) = world.linked.get_mut(id) else { return };
                    linked.nodes = network.nodes;
                    encode(&Message::Linked { linked: linked_views(&world.linked) })
                }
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
                            let (device, reason) = (event.device.clone(), reason.clone());
                            self.automations.tell(&mut world, News::Failed { automation, origin, device, reason });
                        }
                    }
                    EventKind::CommandUpdated { id, status: CommandStatus::Confirmed } => {
                        world.asked.remove(id);
                    }
                    EventKind::CommandUpdated { .. } => {}
                }
                self.extensions.notify(&event);
                if !matches!(event.kind, EventKind::CommandUpdated { .. }) {
                    self.automations.tell(&mut world, News::Event(event.clone()));
                }
                encode(&Message::Event { event: &event })
            }
        };
        // Une erreur veut dire qu'aucune interface n'est ouverte.
        let _ = self.messages.send(message);
    }

    /// Un appareil ajouté à la main vient d'être relié.
    pub(crate) fn joins(&self, source: &Source, network: &Network) -> bool {
        let Source::Extension(id) = source else { return false };
        let world = self.world();
        let Some(linked) = world.linked.get(id) else { return false };
        let ready = |nodes: &[Node], address: &str| {
            nodes.iter().any(|node| node.address == address && node.progress == Progress::Ready)
        };
        let mut joined = network.nodes.iter().filter(|node| node.progress == Progress::Ready);
        joined.any(|node| !ready(&linked.nodes, &node.address))
    }

    /// Une extension commence à relier des appareils du réseau, ou s'arrête. Son
    /// nom vient avec la façon de les relier : par un accord à l'écran, ou par Bluetooth.
    pub(crate) fn link(&self, id: &ExtensionId, running: Option<(String, Way)>) {
        let mut world = self.world();
        match running {
            Some((name, way)) => {
                world.linked.insert(id.clone(), Linked { name, way, nodes: Vec::new() });
            }
            None if world.linked.remove(id).is_none() => return,
            None => {}
        }
        let _ = self.messages.send(encode(&Message::Linked { linked: linked_views(&world.linked) }));
    }

    /// Une extension commence ou cesse d'apporter des appareils.
    pub(crate) fn supplied(&self, source: &Source, running: bool) {
        let mut world = self.world();
        let shipped = !matches!(source, Source::Extension(_));
        // Rien à montrer : elle n'apporte encore rien, ou n'a jamais rien apporté.
        if !shipped && (running || !world.sources.values().any(|known| known == source)) {
            return;
        }
        let network = running.then(Network::default);
        match source {
            Source::Zigbee => world.network = network,
            Source::Matter => world.matter = network,
            Source::Esphome => world.esphome = network,
            Source::Extension(_) => {}
        }
        if running {
            world.offline.insert(source.clone());
        } else {
            world.set_devices(source, Vec::new());
            let known = world.known();
            self.automations.tell(&mut world, News::Devices(known));
            world.offline.remove(source);
            if world.offline.is_empty() {
                self.automations.tell(&mut world, News::Ready);
            }
        }
        let _ = self.messages.send(world.snapshot());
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
            (Links::Real(next), Some(source)) => match self.extensions.courier(&source) {
                Some(courier) => courier.send(numbered(next), device, command).await.is_ok(),
                None => false,
            },
            (Links::Real(_), None) => false,
        };
        if sent { Ok(()) } else { Err("le serveur s'arrête".into()) }
    }

    /// Transmet le changement d'un réglage décrit par une extension, ou explique le refus.
    pub(crate) async fn adjust(&self, device: DeviceId, control: String, value: Option<Reading>) -> Result<(), String> {
        let source = {
            let world = self.world();
            settable(&world.controls, &device, &control, value.as_ref()).map_err(|error| error.to_string())?;
            world.sources.get(&device).cloned()
        };
        let courier = source.and_then(|source| self.extensions.courier(&source));
        let sent = match (&self.links, courier) {
            (Links::Real(next), Some(courier)) => courier.adjust(following(next), device, control, value).await.is_ok(),
            _ => false,
        };
        if sent { Ok(()) } else { Err("le serveur s'arrête".into()) }
    }

    /// Les mesures actuelles à garder dans l'historique. Une valeur qui n'est
    /// plus à jour n'y entre pas.
    pub(crate) fn measures(&self) -> Vec<Sample> {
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
    /// Les appareils, tels que les automatisations les voient.
    fn known(&self) -> Vec<Known> {
        let devices = self.home.devices().map(|device| Known {
            device: device.clone(),
            states: self.states.get(&device.id).map(|states| states.iter().collect()).unwrap_or_default(),
            available: !self.unavailable.contains(&device.id),
        });
        devices.collect()
    }

    /// Tout ce qu'il faut pour exécuter les automatisations.
    pub(crate) fn surroundings(&self) -> Surroundings {
        Surroundings {
            zone: system_zone(),
            place: self.place.clone(),
            occupied: self.occupied,
            ready: self.offline.is_empty(),
            devices: self.known(),
            scenes: self.scenes.clone(),
            automations: self.automations.clone(),
            pending: self.pending.clone(),
        }
    }

    /// Vérifie qu'un appareil sait exécuter une commande, ou explique le refus.
    pub(crate) fn accepts(&self, device: &DeviceId, command: Command) -> Result<(), String> {
        match self.home.device(device) {
            Some(known) => known.accepts(command).map_err(|error| error.to_string()),
            None => Err(format!("l'appareil {device} n'existe pas")),
        }
    }

    pub(crate) fn is_camera(&self, device: &DeviceId) -> bool {
        self.cameras.contains(device)
    }

    /// D'où vient un appareil.
    pub(crate) fn source(&self, device: &DeviceId) -> Option<&Source> {
        self.sources.get(device)
    }

    pub(crate) fn is_simulated(&self) -> bool {
        self.simulated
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
            unseen: &self.unseen,
            cameras: &self.cameras,
            controls: &self.controls,
            maps: &self.maps,
            actions: &self.actions,
            network: self.network.as_ref().map(NetworkView::from),
            matter: self.matter.as_ref().map(MatterView::from),
            esphome: self.esphome.as_ref().map(EsphomeView::from),
            linked: linked_views(&self.linked),
            theme: self.theme,
            cards: &self.cards,
            screens: &self.screens,
            automated: self.automated,
            phrases: self.phrases.0,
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
        self.cameras.retain(|id| self.home.device(id).is_some());
        self.controls.retain(|id, _| self.home.device(id).is_some());
        self.maps.retain(|id, _| self.home.device(id).is_some());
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
    use genkano_model::{Capability, Floor, FloorId, Placement, Position, Rect, Room, RoomId};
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

    fn event(id: &str, kind: EventKind) -> Update {
        Update::Event(Event { at_ms: 1, device: DeviceId::new(id).unwrap(), kind })
    }

    fn hub() -> (Hub, mpsc::Receiver<(DeviceId, Command)>) {
        let mut floor = Floor::new(FloorId::new("rdc").unwrap(), "Rez-de-chaussée", 500, 500);
        let area = Rect { x: 0, y: 0, width: 500, length: 500 };
        floor.add_room(Room::new(RoomId::new("salon").unwrap(), "Salon", area)).unwrap();
        let mut home = Home::default();
        home.add_floor(floor).unwrap();
        let place = Placement { room: RoomId::new("salon").unwrap(), position: Position { x: 1, y: 2 } };
        home.add_device(Device { placement: Some(place), ..lamp("a", "A") }).unwrap();
        home.add_device(lamp("b", "B")).unwrap();
        let (commands, received) = mpsc::channel(4);
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        (Hub::simulated(store, home, BTreeMap::new(), commands, Site::default()).unwrap().0, received)
    }

    fn json(message: &Utf8Bytes) -> Value {
        serde_json::from_str(message).unwrap()
    }

    #[tokio::test]
    async fn drawn_maps_belong_to_their_source() {
        use genkano_link::{Map, Point, Sign, Zone};

        let (hub, _commands) = hub();
        let source = Source::Extension("essai".to_owned().try_into().unwrap());
        hub.apply(&source, Update::Devices(vec![lamp("essai:a", "Robot")]));
        let (_, mut messages) = hub.subscribe();
        let outline = vec![[(0, 0), (4, 0), (4, 4)].map(|(x, y)| Point { x, y }).to_vec()];
        let map = Map::new(4, 4, vec![Zone { name: "Cuisine".into(), outline, control: None }]).unwrap();
        let id = |text: &str| DeviceId::new(text).unwrap();
        let maps = Maps::from([(id("essai:a"), map.clone()), (id("b"), map)]);
        hub.apply(&source, Update::Maps(maps.clone()));
        let told = json(&messages.try_recv().unwrap());
        assert_eq!((&told["type"], told["maps"].as_object().unwrap().len()), (&json!("maps"), 1));
        hub.apply(&source, Update::Maps(maps));

        let mark = Mark { sign: Sign::Device, at: Point { x: 1, y: 2 }, heading: None };
        let marks = || Update::Marks { device: id("essai:a"), marks: vec![mark] };
        hub.apply(&Source::Zigbee, marks());
        hub.apply(&source, marks());
        hub.apply(&source, marks());
        let wanted = json!([{"sign": "device", "at": [1, 2]}]);
        assert_eq!(json(&messages.try_recv().unwrap()), json!({"type": "marks", "device": "essai:a", "marks": wanted}));
        assert!(messages.try_recv().is_err());
        assert_eq!(json(&hub.subscribe().0)["maps"]["essai:a"]["marks"], wanted);

        hub.apply(&source, Update::Devices(Vec::new()));
        assert_eq!(json(&hub.subscribe().0)["maps"], json!({}));
    }

    #[tokio::test]
    async fn described_controls_belong_to_their_source() {
        use genkano_link::{Control, Shape};

        let (hub, _commands) = hub();
        let source = Source::Extension("essai".to_owned().try_into().unwrap());
        hub.apply(&source, Update::Devices(vec![lamp("essai:a", "Robot")]));
        let (_, mut messages) = hub.subscribe();
        let dial = Control::new("turbo".into(), "Turbo".into(), Shape::Switch, None).unwrap();
        let id = |text: &str| DeviceId::new(text).unwrap();
        let panels = Panels::from([(id("essai:a"), vec![dial.clone()]), (id("b"), vec![dial])]);
        hub.apply(&source, Update::Controls(panels.clone()));
        let wanted = json!({"essai:a": [{"id": "turbo", "name": "Turbo", "kind": "switch", "value": null}]});
        assert_eq!(json(&messages.try_recv().unwrap()), json!({"type": "controls", "controls": wanted}));
        hub.apply(&source, Update::Controls(panels));
        assert!(messages.try_recv().is_err());

        let reading =
            || Update::Reading { device: id("essai:a"), control: "turbo".into(), value: Some(Reading::On(true)) };
        hub.apply(&Source::Zigbee, reading());
        hub.apply(&source, reading());
        let told = json!({"type": "reading", "device": "essai:a", "control": "turbo", "value": true});
        assert_eq!(json(&messages.try_recv().unwrap()), told);
        assert!(messages.try_recv().is_err());
        assert_eq!(json(&hub.subscribe().0)["controls"]["essai:a"][0]["value"], true);

        let refused = hub.adjust(id("essai:a"), "turbo".into(), None).await;
        assert_eq!(refused, Err("ce réglage n'accepte pas cette valeur".into()));
        let refused = hub.adjust(id("b"), "turbo".into(), Some(Reading::On(true))).await;
        assert_eq!(refused, Err("cet appareil n'a pas ce réglage".into()));
    }

    #[test]
    fn a_new_subscriber_gets_the_current_state() {
        let (hub, _commands) = hub();
        hub.apply(&Source::Zigbee, Update::Online(true));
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
        let warm = State::Temperature(genkano_model::Celsius::new(214).unwrap());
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
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "Lustre"), lamp("c", "C")]));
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
        let hub = Hub::real(Arc::new(Store::open(":memory:".as_ref()).unwrap()), Site::default()).unwrap().0;
        let ids = || -> Vec<_> {
            let snapshot = json(&hub.subscribe().0);
            let devices = snapshot["home"]["devices"].as_array().unwrap().clone();
            devices.into_iter().map(|device| device["id"].as_str().unwrap().to_owned()).collect()
        };
        hub.apply(&Source::Matter, Update::Devices(vec![lamp("m", "M")]));
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "A"), lamp("b", "B")]));
        assert_eq!(ids(), ["a", "b", "m"]);
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("b", "B")]));
        assert_eq!(ids(), ["b", "m"]);
        hub.apply(&Source::Matter, Update::Devices(Vec::new()));
        assert_eq!(ids(), ["b"]);

        hub.apply(&Source::Matter, Update::Online(false));
        assert_eq!(json(&hub.subscribe().0)["offline"], json!(["matter"]));
        hub.apply(&Source::Matter, Update::Online(true));
        hub.apply(&Source::Matter, Update::Network(Network { bluetooth: true, ..Network::default() }));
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
        let path = std::env::temp_dir().join(format!("genkano-{}-plan.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), Site::default()).unwrap().0;
        let hub = open();
        hub.set_plan(0, plan("bureau", "a")).await.unwrap();
        drop(hub);

        let hub = open();
        // Un plan modifié avant l'arrivée des appareils ne perd pas leur place.
        hub.set_plan(1, plan("bureau", "autre")).await.unwrap();
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "A")]));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["revision"], 2);
        assert_eq!(snapshot["home"]["devices"][0]["placement"]["room"], "bureau");
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_hidden_device_stays_hidden_and_keeps_working() {
        let path = std::env::temp_dir().join(format!("genkano-{}-hidden.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), Site::default()).unwrap().0;
        let id = |text: &str| DeviceId::new(text).unwrap();
        let hub = open();
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "A"), lamp("b", "B")]));
        let (_, mut messages) = hub.subscribe();
        hub.set_hidden(vec![id("a"), id("b")], true).await.unwrap();
        assert_eq!(json(&messages.try_recv().unwrap()), json!({"type": "hidden", "hidden": ["a", "b"]}));
        hub.set_hidden(vec![id("b")], false).await.unwrap();
        // Une liste refusée ne change rien, même pour ses appareils connus.
        assert!(matches!(hub.set_hidden(vec![id("b"), id("z")], true).await, Err(HideRefused::Unknown(_))));
        drop(hub);

        // Le choix attend le retour de l'appareil, qui reste dans la maison.
        let hub = open();
        assert_eq!(json(&hub.subscribe().0)["hidden"], json!(["a"]));
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "A")]));
        let snapshot = json(&hub.subscribe().0);
        assert_eq!(snapshot["hidden"], json!(["a"]));
        assert_eq!(snapshot["home"]["devices"][0]["id"], "a");
        assert!(hub.world().accepts(&id("a"), Command::SetPower(true)).is_ok());
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn hidden_details_survive_a_restart() {
        let path = std::env::temp_dir().join(format!("genkano-{}-details.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), Site::default()).unwrap().0;
        let id = |text: &str| DeviceId::new(text).unwrap();
        let details = |value: Value| serde_json::from_value::<Details>(value).unwrap();
        let hub = open();
        hub.apply(&Source::Zigbee, Update::Devices(vec![lamp("a", "A"), lamp("b", "B")]));
        let (_, mut messages) = hub.subscribe();
        hub.conceal(id("a"), details(json!(["battery", "action"]))).await.unwrap();
        let told = json!({"type": "concealed", "concealed": {"a": ["action", "battery"]}});
        assert_eq!(json(&messages.try_recv().unwrap()), told);
        hub.conceal(id("b"), details(json!(["battery"]))).await.unwrap();
        hub.conceal(id("b"), details(json!([]))).await.unwrap();
        assert!(matches!(hub.conceal(id("z"), Details::default()).await, Err(HideRefused::Unknown(_))));
        drop(hub);
        assert_eq!(json(&open().subscribe().0)["concealed"], told["concealed"]);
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
