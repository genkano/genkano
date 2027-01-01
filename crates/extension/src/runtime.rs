use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use genkano_link::Update;
use genkano_model::{Capability, Command, DeviceId, DeviceStates, Event, EventKind, RoomId};
use thiserror::Error;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use wasmtime::component::{Component, HasSelf, InstancePre, Linker, ResourceTable};
use wasmtime::{Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::bluetooth::{Connection as BluetoothConnection, MAX_VALUE, Unsent};
use crate::catalog::{INTERFACE, fingerprint, knows};
use crate::esphome::{Connection as EsphomeConnection, MAX_SENT};
use crate::kept::{self, Kept};
use crate::linking::{SignIn, SignIns};
use crate::live::{Viewings, Watching};
use crate::manifest::Local;
use crate::matter::Connection as MatterConnection;
use crate::mqtt::{Connection, Filter};
use crate::named::{self, Named};
use crate::network::{Prepared, client, public_roots, tls};
use crate::peers::{Connection as PeersConnection, Hardware, Way};
use crate::provider::Provider;
use crate::screens::{Visit, Visits};
use crate::signature::{self, Author};
use crate::sockets::{self, Sockets};
use crate::stream::Streams;
use crate::tunnel::{Exposing, Exposings};
use crate::{Account, Address, Card, CardId, Grant, LinkedAccount, Manifest};
use bindings::genkano::extension::{
    account, automation, bluetooth, cards, clock, controls, esphome, history, home, host, live, maps, matter, mqtt,
    network, peers, provider, screens, sockets as socket, tunnel, types,
};

pub(crate) mod bindings {
    #![allow(missing_docs)]
    wasmtime::component::bindgen!({
        path: "wit",
        imports: { "genkano:extension/history": async },
        exports: { default: async },
        additional_derives: [serde::Serialize, serde::Deserialize],
    });
}

/// Un programme plus gros est refusé avant d'être compilé.
pub const MAX_PROGRAM: usize = 16 * 1024 * 1024;
const MAX_MEMORY: usize = 32 * 1024 * 1024;
const MAX_TABLE: usize = 20_000;
/// La limite de mémoire vaut pour chacune : une seule est permise.
const MAX_MEMORIES: usize = 1;
/// Tables et modules d'une même extension.
const MAX_PARTS: usize = 16;
/// Objets que l'hôte garde pour elle, comme ses attentes.
const MAX_RESOURCES: usize = 1_000;
/// Le temps donné à l'extension pour se préparer, puis pour chaque évènement.
const START_TIME: Duration = Duration::from_secs(10);
const EVENT_TIME: Duration = Duration::from_secs(2);
/// Un écran lit parfois deux ans de mesures sur une carte SD.
pub(crate) const VISIT_TIME: Duration = Duration::from_secs(10);
/// Une extension qui calcule laisse la place aux autres à chaque battement.
const BEAT: Duration = Duration::from_millis(10);
const MAX_LINE: usize = 500;
/// Lignes de journal et commandes permises en une minute.
const MAX_LINES: u32 = 60;
const MAX_COMMANDS: u32 = 60;
/// Un écran mural en envoie plusieurs par seconde pendant qu'un doigt glisse.
const MAX_SCREEN_COMMANDS: u32 = 1_200;
/// Demandes au réseau permises en une minute, et à la fois.
const MAX_REQUESTS: u32 = 60;
const MAX_WAITING: usize = 4;
/// Messages MQTT, Matter, ESPHome et locaux permis en une minute : un par appareil à la connexion, et plus.
const MAX_PUBLISHED: u32 = 6_000;
const MAX_PAYLOAD: usize = 64 * 1024;
/// Commandes et réponses d'un moteur d'automatisations permises en une minute :
/// une grande maison peut tout éteindre plusieurs fois.
const MAX_TOLD: u32 = 12_000;
const MAX_WISH: usize = 4 * 1024 * 1024;
const SHORTEST_WAKE: Duration = Duration::from_millis(5);
const MAX_SAVED: usize = 64 * 1024;
/// Le passé est rangé par tranches de cinq minutes.
const MIN_STEP_S: u32 = 300;
const MAX_POINTS: i64 = 1000;
/// Un mois jour par jour, ou une journée heure par heure, tiennent largement.
const MAX_EDGES: usize = 61;
const MINUTE: Duration = Duration::from_secs(60);

/// Une pièce telle que la maison la montre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRoom {
    /// L'identifiant de la pièce.
    pub id: RoomId,
    /// Son nom, qu'une autre pièce peut aussi porter.
    pub name: String,
}

/// Un appareil tel que la maison le montre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDevice {
    /// L'identifiant de l'appareil.
    pub id: DeviceId,
    /// Son nom.
    pub name: String,
    /// Sa pièce, s'il est sur le plan.
    pub room: Option<SeenRoom>,
    /// Tout ce qu'il sait faire. L'extension n'en voit que la part permise.
    pub capabilities: Vec<Capability>,
}

/// Une tranche du passé d'une mesure, dans l'unité brute du modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    /// Le début de la tranche.
    pub at_s: i64,
    /// La valeur la plus basse.
    pub low: i64,
    /// La moyenne.
    pub mean: i64,
    /// La valeur la plus haute.
    pub high: i64,
}

/// L'énergie d'un appareil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Used {
    /// L'appareil, peut-être retiré depuis.
    pub device: DeviceId,
    /// En joules, pour chaque durée demandée.
    pub joules: Vec<i64>,
}

/// Le passé n'a pas pu être lu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("historique illisible")]
pub struct HistoryError;

/// Une réponse lue sur le disque.
pub type Gathered<T> = Pin<Box<dyn Future<Output = Result<Vec<T>, HistoryError>> + Send>>;

/// La maison refuse une commande déjà permise à l'extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    /// L'appareil a disparu.
    #[error("appareil inconnu")]
    UnknownDevice,
    /// L'appareil n'a pas cette commande.
    #[error("commande impossible pour cet appareil")]
    Unsupported,
    /// Trop de commandes attendent déjà.
    #[error("la maison est occupée")]
    Busy,
}

/// La maison vue par le moteur. Les droits sont vérifiés avant chaque appel.
/// Aucune de ces fonctions ne doit attendre, sauf celles qui rendent un futur.
pub trait House: Send + Sync + 'static {
    /// Tous les appareils.
    fn devices(&self) -> Vec<SeenDevice>;
    /// Un appareil et ses dernières valeurs.
    fn device(&self, id: &DeviceId) -> Option<(SeenDevice, DeviceStates)>;
    /// La latitude et la longitude de la maison, si elles sont réglées.
    fn place(&self) -> Option<(f64, f64)>;
    /// Met une commande dans la file de la maison.
    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal>;
    /// La mémoire de l'extension.
    fn saved(&self) -> Vec<u8>;
    /// Remplace la mémoire de l'extension.
    fn save(&self, data: Vec<u8>);
    /// Le passé d'une mesure, par tranches de `step_s` secondes. La mesure en a un.
    fn measures(&self, device: DeviceId, capability: Capability, range: Range<i64>, step_s: i64) -> Gathered<Measure>;
    /// L'énergie de chaque appareil entre ces dates, qui se suivent.
    fn energy(&self, edges: Vec<i64>) -> Gathered<Used>;
    /// Remplace les cartes que l'extension montre.
    fn show(&self, cards: Vec<Card>);
    /// Un changement des appareils que l'extension apporte, déjà vérifié.
    fn update(&self, update: Update);
}

/// Ce message n'a pas de sens pour la maison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("message illisible")]
pub struct Unreadable;

/// Les automatisations, côté maison. L'extension qui les exécute reçoit ses
/// nouvelles dans l'ordre.
pub trait Rules: Send + Sync + 'static {
    /// Une extension est prête : elle attend d'abord toute la maison.
    fn begin(&self);
    /// La prochaine nouvelle. Ce futur peut être abandonné sans rien perdre.
    fn news(&self) -> Pin<Box<dyn Future<Output = String> + Send>>;
    /// Ce que l'extension demande.
    fn heard(&self, message: String) -> Result<(), Unreadable>;
    /// L'extension s'est arrêtée.
    fn end(&self);
}

/// L'extension ne peut pas être chargée.
#[derive(Debug, Error)]
pub enum LoadError {
    /// Le programme a changé depuis sa signature.
    #[error("sa signature ne correspond pas, le fichier a été modifié ou abîmé")]
    Altered,
    /// Le fichier est trop gros.
    #[error("le programme dépasse {} Mo", MAX_PROGRAM / 1024 / 1024)]
    TooBig,
    /// Le fichier n'est pas une extension pour cette version de Genkano.
    #[error("ce programme n'est pas une extension compatible : {0}")]
    Incompatible(String),
    /// La fiche écrite dans le programme manque ou n'est pas valide.
    #[error("la fiche de l'extension est illisible, {0}")]
    Manifest(String),
}

/// Une extension s'est arrêtée. Elle seule est touchée.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Failure {
    /// Elle n'a pas répondu à temps.
    #[error("elle n'a pas répondu à temps")]
    TooSlow,
    /// Elle a planté, ou dépassé sa mémoire.
    #[error("elle a planté : {0}")]
    Crashed(String),
    /// Elle a refusé de démarrer.
    #[error("elle n'a pas pu démarrer : {0}")]
    NotStarted(String),
}

/// Compile et prépare les extensions. Un seul suffit pour toute la maison.
#[derive(Clone)]
pub struct Runtime {
    kept: Option<Kept>,
    engine: Engine,
    linker: Arc<Linker<Guest>>,
    /// Seulement ce dont les bibliothèques standard ont besoin.
    bare: Arc<Linker<Guest>>,
    pulse: Arc<Pulse>,
    client: reqwest::Client,
    tls: Arc<rustls::ClientConfig>,
}

/// Une extension compilée, prête à être lancée si elle convient encore.
#[derive(Clone)]
pub struct Program {
    fingerprint: Arc<str>,
    manifest: Manifest,
    author: Option<Author>,
    /// Absent d'un programme que cette version de Genkano ne sait pas lancer.
    ready: Option<Ready>,
}

/// Comment l'extension est reliée à l'hôte.
#[derive(Clone)]
enum Ready {
    /// Faite pour cette version de l'interface.
    Typed(bindings::ExtensionPre<Guest>),
    /// Faite pour une autre, reliée par les noms.
    Named(InstancePre<Guest>),
}

impl Program {
    /// Reprend un programme que [`Runtime::load`] a trouvé incompatible. Il se
    /// montre et se remplace, mais ne démarre pas.
    pub fn outdated(program: &[u8]) -> Result<Self, LoadError> {
        let manifest = Manifest::within(program).map_err(|error| LoadError::Manifest(shortened(&error)))?;
        let author = signature::author(program).map_err(|_| LoadError::Altered)?;
        Ok(Self { fingerprint: fingerprint(program).into(), manifest, author, ready: None })
    }

    /// Cette version de Genkano sait la lancer.
    pub fn is_compatible(&self) -> bool {
        self.ready.is_some()
    }

    /// Qui a signé le programme, ou rien sans signature.
    pub fn author(&self) -> Option<Author> {
        self.author
    }

    /// L'empreinte SHA-256 du programme, celle que le magasin annonce.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Qui elle est, et ce qu'elle demande.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
}

impl Runtime {
    /// Prépare le moteur et le fil qui rythme les extensions.
    pub fn new(kept: Option<Kept>) -> Result<Self, LoadError> {
        let engine = kept::engine(kept.as_ref())?;
        let mut linker = Linker::new(&engine);
        // Les bibliothèques standard en ont besoin. Le contexte donné reste vide.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(incompatible)?;
        let bare = Arc::new(linker.clone());
        bindings::Extension::add_to_linker::<_, HasSelf<_>>(&mut linker, |guest| guest).map_err(incompatible)?;
        let pulse = Pulse::start(engine.clone());
        let client = client(public_roots()).map_err(LoadError::Incompatible)?;
        let tls = tls(public_roots()).map_err(LoadError::Incompatible)?;
        Ok(Self { engine, linker: Arc::new(linker), bare, pulse, client, tls, kept })
    }

    /// Vérifie et compile une extension. Le travail peut prendre plusieurs
    /// secondes sur une petite machine : il se fait à côté du serveur.
    pub async fn load(&self, program: Vec<u8>) -> Result<Program, LoadError> {
        if program.len() > MAX_PROGRAM {
            return Err(LoadError::TooBig);
        }
        let Self { engine, linker, bare, kept, .. } = self.clone();
        let compiled = tokio::task::spawn_blocking(move || {
            let manifest = Manifest::within(&program).map_err(|error| LoadError::Manifest(shortened(&error)))?;
            let author = signature::author(&program).map_err(|_| LoadError::Altered)?;
            if let Some(kept) = kept {
                kept.prepare(&program);
            }
            if let Some(needs) = manifest.needs().filter(|needs| !knows(needs)) {
                return Err(LoadError::Incompatible(format!(
                    "elle demande l'interface {needs}, celle-ci est {INTERFACE}"
                )));
            }
            let component = Component::from_binary(&engine, &program).map_err(incompatible)?;
            let ready = match linker.instantiate_pre(&component).and_then(bindings::ExtensionPre::new) {
                Ok(ready) => Ready::Typed(ready),
                Err(_) => Ready::Named(named::link(&engine, &bare, &component).map_err(incompatible)?),
            };
            let fingerprint = fingerprint(&program).into();
            Ok(Program { fingerprint, manifest, author, ready: Some(ready) })
        });
        compiled.await.map_err(|error| LoadError::Incompatible(error.to_string()))?
    }

    /// Lance une extension et la laisse se préparer.
    pub(crate) async fn launch(
        &self,
        program: &Program,
        label: Arc<str>,
        grant: Arc<Grant>,
        house: Arc<dyn House>,
        provider: Arc<Provider>,
        connections: Connections,
    ) -> Result<Instance, Failure> {
        let Some(prepared) = &program.ready else {
            return Err(Failure::NotStarted("elle est faite pour une autre version de Genkano".into()));
        };
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY)
            .memories(MAX_MEMORIES)
            .table_elements(MAX_TABLE)
            .tables(MAX_PARTS)
            .instances(MAX_PARTS)
            .build();
        let mut table = ResourceTable::new();
        table.set_max_capacity(MAX_RESOURCES);
        let commands = if grant.permissions.esphome() { MAX_SCREEN_COMMANDS } else { MAX_COMMANDS };
        let guest = Guest {
            label,
            grant,
            house,
            limits,
            wasi: WasiCtx::builder().allow_tcp(false).allow_udp(false).build(),
            table,
            lines: Budget::new(MAX_LINES),
            commands: Budget::new(commands),
            wake: None,
            client: self.client.clone(),
            requests: Budget::new(MAX_REQUESTS),
            asked: 0,
            waiting: JoinSet::new(),
            streams: Streams::new(Arc::clone(&self.tls)),
            provider,
            connections,
            published: Budget::new(MAX_PUBLISHED),
            visits: Visits::default(),
            exposings: Exposings::default(),
            viewings: Viewings::default(),
            sign_ins: SignIns::default(),
            sockets: Sockets::new(),
            told: Budget::new(MAX_TOLD),
        };
        let mut store = Store::new(&self.engine, guest);
        store.limiter(|guest| &mut guest.limits);
        store.set_epoch_deadline(1);
        // Une vraie pause, et non un simple tour de file : sinon Tokio ne relit
        // le réseau et l'heure que tous les 61 tours. Elle laisse aussi libre au
        // moins la moitié d'un cœur.
        store.epoch_deadline_callback(|_| Ok(UpdateDeadline::YieldCustom(1, Box::pin(sleep(BEAT)))));
        let _beating = self.pulse.beat();
        let ready = timeout(START_TIME, async {
            Ok(match prepared {
                Ready::Typed(prepared) => {
                    let extension = prepared.instantiate_async(&mut store).await?;
                    let started = extension.call_start(&mut store).await?;
                    (Exported::Typed(extension), started)
                }
                Ready::Named(prepared) => {
                    let extension = Named::instantiate(prepared, &mut store).await?;
                    let started = extension.start(&mut store).await?;
                    (Exported::Named(extension), started)
                }
            })
        });
        let (extension, started) = finished(ready.await)?;
        started.map_err(|reason| Failure::NotStarted(shortened(&reason)))?;
        Ok(Instance { extension, store, pulse: Arc::clone(&self.pulse) })
    }
}

pub(crate) fn incompatible(error: wasmtime::Error) -> LoadError {
    LoadError::Incompatible(shortened(&format!("{error:#}")))
}

fn finished<T>(result: Result<wasmtime::Result<T>, tokio::time::error::Elapsed>) -> Result<T, Failure> {
    match result {
        Err(_) => Err(Failure::TooSlow),
        Ok(Err(error)) => Err(Failure::Crashed(shortened(&error.root_cause().to_string()))),
        Ok(Ok(value)) => Ok(value),
    }
}

enum Exported {
    Typed(bindings::Extension),
    Named(Named),
}

impl Exported {
    async fn handle(&self, store: &mut Store<Guest>, event: &types::Event) -> wasmtime::Result<()> {
        match self {
            Self::Typed(extension) => extension.call_handle(store, event).await,
            Self::Named(extension) => extension.handle(store, event).await,
        }
    }
}

/// Une extension en marche. Après un échec, elle ne doit plus servir.
pub(crate) struct Instance {
    extension: Exported,
    store: Store<Guest>,
    pulse: Arc<Pulse>,
}

impl Instance {
    /// Le réveil demandé par l'extension.
    pub(crate) fn wake(&self) -> Option<Instant> {
        self.store.data().wake
    }

    /// Attend la réponse d'une demande au réseau, ou une nouvelle d'un appareil
    /// local. Peut être abandonné sans rien perdre.
    pub(crate) async fn heard(&mut self) -> Option<types::Event> {
        let Guest { waiting, streams, sockets, connections, .. } = self.store.data_mut();
        let peers = async {
            // Une fiche demande un seul des deux.
            match (&mut connections.peers, &mut connections.bluetooth) {
                (Some(peers), _) => peers.next().await,
                (None, Some(peers)) => peers.next().await,
                (None, None) => std::future::pending().await,
            }
        };
        tokio::select! {
            Some(answer) = waiting.join_next() => answer.ok().map(types::Event::Answered),
            answer = streams.next() => Some(types::Event::Answered(answer)),
            event = sockets.next() => Some(event),
            event = peers => Some(event),
        }
    }

    pub(crate) async fn timer(&mut self) -> Result<(), Failure> {
        self.store.data_mut().wake = None;
        self.handle(types::Event::Timer).await
    }

    pub(crate) async fn tapped(&mut self, card: CardId, button: CardId) -> Result<(), Failure> {
        self.handle(types::Event::Tapped(types::Tap { card: card.into(), button: button.into() })).await
    }

    /// Transmet un évènement qui ne concerne qu'elle.
    pub(crate) async fn direct(&mut self, event: types::Event) -> Result<(), Failure> {
        let connections = &mut self.store.data_mut().connections;
        if let Some(broker) = &mut connections.broker {
            broker.seen(&event);
        }
        if let Some(matter) = &mut connections.matter {
            matter.seen(&event);
        }
        if let Some(boards) = &mut connections.esphome {
            boards.seen(&event);
        }
        self.handle(event).await
    }

    /// Transmet un évènement, si l'extension a le droit de le connaître.
    pub(crate) async fn event(&mut self, event: Event) -> Result<(), Failure> {
        match visible(&self.store.data().grant, &*self.store.data().house, event) {
            Some(event) => self.handle(event).await,
            None => Ok(()),
        }
    }

    /// Demande un écran. La réponse part d'elle-même vers la personne.
    pub(crate) async fn visited(&mut self, visit: Visit) -> Result<(), Failure> {
        match self.store.data_mut().visits.open(visit) {
            Some(visit) => self.handle_within(types::Event::Visited(visit), VISIT_TIME).await,
            None => Ok(()),
        }
    }

    /// Demande un tunnel. La réponse part d'elle-même vers la personne.
    pub(crate) async fn exposing(&mut self, exposing: Exposing) -> Result<(), Failure> {
        let exposure = self.store.data_mut().exposings.open(exposing);
        self.handle(types::Event::Exposing(exposure)).await
    }

    /// Transmet ce que fait une personne qui regarde une caméra.
    pub(crate) async fn watching(&mut self, watching: Watching) -> Result<(), Failure> {
        match self.store.data_mut().viewings.follow(watching) {
            Some(event) => self.handle(event).await,
            None => Ok(()),
        }
    }

    /// Fait relier le compte. Chaque étape part d'elle-même vers la personne.
    pub(crate) async fn signing_in(&mut self, asked: SignIn) -> Result<(), Failure> {
        let asked = self.store.data_mut().sign_ins.open(asked);
        self.handle(types::Event::Linking(asked)).await
    }

    /// Plus personne n'attend que le compte soit relié.
    pub(crate) async fn sign_in_stopped(&mut self, id: u64) -> Result<(), Failure> {
        if self.store.data_mut().sign_ins.stop(id) {
            self.handle(types::Event::LinkingStopped(id)).await?;
        }
        Ok(())
    }

    /// Transmet une nouvelle au moteur d'automatisations. La première contient
    /// toute la maison : elle peut prendre plus de temps.
    pub(crate) async fn news(&mut self, news: String) -> Result<(), Failure> {
        self.handle_within(types::Event::Automation(news), VISIT_TIME).await
    }

    async fn handle(&mut self, event: types::Event) -> Result<(), Failure> {
        self.handle_within(event, EVENT_TIME).await
    }

    async fn handle_within(&mut self, event: types::Event, time: Duration) -> Result<(), Failure> {
        // Le temps passé à attendre ne compte pas : sans cela, chaque évènement
        // commencerait par une pause.
        self.store.set_epoch_deadline(2);
        let _beating = self.pulse.beat();
        finished(timeout(time, self.extension.handle(&mut self.store, &event)).await)
    }
}

/// Ce que l'extension reçoit d'un évènement de la maison, ou rien.
fn visible(grant: &Grant, house: &dyn House, Event { device, kind, .. }: Event) -> Option<types::Event> {
    match kind {
        EventKind::StateChanged(state) if grant.may_read(&device, state.capability()) => {
            Some(types::Event::StateChanged(types::StateChange { device: device.into(), state: state.into() }))
        }
        EventKind::ActionTriggered(action) => {
            let (seen, _) = house.device(&device)?;
            shown(grant, seen).map(|_| types::Event::Pressed(types::Press { device: device.into(), action }))
        }
        _ => None,
    }
}

/// L'appareil réduit à ce que l'extension peut en connaître.
fn shown(grant: &Grant, SeenDevice { id, name, room, capabilities }: SeenDevice) -> Option<types::Device> {
    let capabilities: Vec<_> =
        capabilities.into_iter().filter(|&one| grant.may_see(&id, one)).map(types::Capability::from).collect();
    let room = room.map(|SeenRoom { id, name }| types::Room { id: id.into(), name });
    (!capabilities.is_empty()).then(|| types::Device { id: id.into(), name, room, capabilities })
}

/// Les connexions que l'hôte garde pour une extension, si elle y a droit.
pub(crate) struct Connections {
    pub(crate) broker: Option<Connection>,
    pub(crate) matter: Option<MatterConnection>,
    pub(crate) esphome: Option<EsphomeConnection>,
    pub(crate) peers: Option<PeersConnection>,
    pub(crate) bluetooth: Option<BluetoothConnection>,
    pub(crate) account: Option<LinkedAccount>,
    pub(crate) rules: Option<Arc<dyn Rules>>,
}

/// Ce que l'hôte garde pour une extension.
pub(crate) struct Guest {
    label: Arc<str>,
    grant: Arc<Grant>,
    house: Arc<dyn House>,
    limits: StoreLimits,
    wasi: WasiCtx,
    table: ResourceTable,
    lines: Budget,
    commands: Budget,
    wake: Option<Instant>,
    client: reqwest::Client,
    requests: Budget,
    asked: u32,
    /// Les demandes en cours. Elles s'arrêtent avec l'extension.
    waiting: JoinSet<types::Answer>,
    streams: Streams,
    provider: Arc<Provider>,
    connections: Connections,
    published: Budget,
    visits: Visits,
    exposings: Exposings,
    viewings: Viewings,
    sign_ins: SignIns,
    sockets: Sockets,
    told: Budget,
}

impl WasiView for Guest {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl types::Host for Guest {}

impl home::Host for Guest {
    fn devices(&mut self) -> Vec<types::Device> {
        self.house.devices().into_iter().filter_map(|device| shown(&self.grant, device)).collect()
    }

    fn place(&mut self) -> Option<home::Coordinates> {
        let (latitude, longitude) = self.house.place().filter(|_| self.grant.permissions.place())?;
        let near = |degrees: f64| (degrees * 10.0).round() / 10.0;
        Some(home::Coordinates { latitude: near(latitude), longitude: near(longitude) })
    }

    fn states(&mut self, device: String) -> Vec<types::State> {
        let Some((id, (_, states))) =
            DeviceId::new(device).ok().and_then(|id| Some((id.clone(), self.house.device(&id)?)))
        else {
            return Vec::new();
        };
        states.iter().filter(|state| self.grant.may_read(&id, state.capability())).map(types::State::from).collect()
    }

    fn send(&mut self, device: String, command: types::Command) -> Result<(), home::Refusal> {
        let id = DeviceId::new(device).map_err(|_| home::Refusal::UnknownDevice)?;
        let (seen, _) = self.house.device(&id).ok_or(home::Refusal::UnknownDevice)?;
        // Un appareil caché et un appareil absent donnent la même réponse.
        let seen = shown(&self.grant, seen).ok_or(home::Refusal::UnknownDevice)?;
        let command = Command::try_from(command).map_err(|_| home::Refusal::InvalidValue)?;
        if !self.grant.may_send(&id, command) {
            return Err(home::Refusal::NotAllowed);
        }
        if !seen.capabilities.contains(&command.target_state().capability().into()) {
            return Err(home::Refusal::Unsupported);
        }
        if !self.commands.spend() {
            return Err(home::Refusal::TooMany);
        }
        self.house.send(id, command).map_err(|refusal| match refusal {
            Refusal::UnknownDevice => home::Refusal::UnknownDevice,
            Refusal::Unsupported => home::Refusal::Unsupported,
            Refusal::Busy => home::Refusal::Busy,
        })
    }
}

impl network::Host for Guest {
    fn fetch(&mut self, request: network::Request) -> Result<u32, network::Refusal> {
        let prepared = Prepared::try_from(request)?;
        let permissions = &self.grant.permissions;
        if !permissions.reaches(&prepared.address) && !self.streams_to(&prepared) {
            return Err(network::Refusal::NotAllowed);
        }
        let owned = permissions.account().is_some_and(|account| account.api().contains(&prepared.address));
        let account = if owned { Some(self.account().ok_or(network::Refusal::NotAllowed)?.clone()) } else { None };
        if self.waiting.len() >= MAX_WAITING || !self.requests.spend() {
            return Err(network::Refusal::TooMany);
        }
        self.asked = self.asked.wrapping_add(1);
        let (request, client) = (self.asked, self.client.clone());
        self.waiting.spawn(async move {
            let response = match account {
                Some(account) => prepared.send_as(client, account).await,
                None => prepared.send(client).await,
            };
            types::Answer { request, response }
        });
        Ok(request)
    }

    fn connect(&mut self, url: String, headers: Vec<types::Header>) -> Result<u32, network::Refusal> {
        let request = network::Request { method: network::Method::Get, url, headers, body: Vec::new() };
        let prepared = Prepared::try_from(request)?;
        if !self.streams_to(&prepared) {
            return Err(network::Refusal::NotAllowed);
        }
        let number = self.asked.wrapping_add(1);
        if !self.requests.spend() || !self.streams.open(number, prepared) {
            return Err(network::Refusal::TooMany);
        }
        self.asked = number;
        Ok(number)
    }

    fn send(&mut self, connection: u32, message: String) -> Result<(), network::Refusal> {
        if message.len() > MAX_PAYLOAD {
            return Err(network::Refusal::TooBig);
        }
        if !self.published.spend() {
            return Err(network::Refusal::TooMany);
        }
        match self.streams.send(connection, message) {
            Some(true) => Ok(()),
            Some(false) => Err(network::Refusal::TooMany),
            None => Err(network::Refusal::Invalid),
        }
    }

    fn close(&mut self, connection: u32) {
        self.streams.close(connection);
    }
}

impl account::Host for Guest {
    fn state(&mut self) -> account::Standing {
        match &self.connections.account {
            None => account::Standing::Missing,
            Some(account) if account.is_expired() => account::Standing::Expired,
            Some(_) => account::Standing::Linked,
        }
    }

    fn step(&mut self, sign_in: u64, step: account::Stage) {
        self.sign_ins.step(sign_in, step.into());
    }

    fn expired(&mut self) {
        if let Some(account) = &self.connections.account {
            account.give_up();
        }
    }
}

impl socket::Host for Guest {
    fn open(
        &mut self,
        host: String,
        port: u16,
        identity: Option<socket::Identity>,
        authorities: Vec<Vec<u8>>,
    ) -> Result<u32, socket::Refusal> {
        let server = Address::socket(&host, port).ok_or(socket::Refusal::NotAllowed)?;
        if !self.grant.permissions.reaches(&server) {
            return Err(socket::Refusal::NotAllowed);
        }
        let config = sockets::config(identity, authorities).ok_or(socket::Refusal::Invalid)?;
        if !self.published.spend() {
            return Err(socket::Refusal::TooMany);
        }
        self.sockets.open(host, port, config).ok_or(socket::Refusal::TooMany)
    }

    fn send(&mut self, socket: u32, data: Vec<u8>) -> Result<(), socket::Refusal> {
        if data.len() > MAX_PAYLOAD || !self.published.spend() {
            return Err(socket::Refusal::TooMany);
        }
        match self.sockets.send(socket, data) {
            Some(true) => Ok(()),
            Some(false) => Err(socket::Refusal::TooMany),
            None => Err(socket::Refusal::Invalid),
        }
    }

    fn close(&mut self, socket: u32) {
        self.sockets.close(socket);
    }
}

impl Guest {
    /// Le compte relié, si le service l'accepte encore.
    fn account(&self) -> Option<&LinkedAccount> {
        self.connections.account.as_ref().filter(|account| !account.is_expired())
    }

    /// Cette demande va au serveur de connexions du compte, ou à celui d'une caméra.
    fn streams_to(&self, prepared: &Prepared) -> bool {
        let permissions = &self.grant.permissions;
        let stream = permissions.account().and_then(Account::stream);
        stream.into_iter().chain(permissions.live()).any(|server| server.covers(&prepared.address))
    }
}

impl provider::Host for Guest {
    fn offer(&mut self, devices: Vec<provider::Offered>) -> Result<(), provider::Refusal> {
        self.provider()?.offer(devices)
    }

    fn reachable(&mut self, online: bool) {
        if let Ok(provider) = self.provider() {
            provider.reachable(online);
        }
    }

    fn tell(&mut self, reports: Vec<provider::Report>) {
        if let Ok(provider) = self.provider() {
            provider.report(reports);
        }
    }

    fn describe(&mut self, network: provider::Network) -> Result<(), provider::Refusal> {
        self.provider()?.describe(network)
    }

    fn sent(&mut self, order: u64, expected: types::State) {
        self.provider.sent(order, expected);
    }

    fn failed(&mut self, order: u64, reason: String) {
        self.provider.failed(order, &shortened(&reason));
    }

    fn answer(&mut self, ask: u64, result: Result<(), provider::Failure>) {
        self.provider.answer(ask, result);
    }
}

impl controls::Host for Guest {
    fn offer(&mut self, panels: Vec<controls::Panel>) -> Result<(), controls::Refusal> {
        self.provider().map_err(|_| controls::Refusal::NotAllowed)?.arrange(panels)
    }

    fn tell(&mut self, readings: Vec<controls::Reading>) {
        if let Ok(provider) = self.provider() {
            provider.read(readings);
        }
    }

    fn sent(&mut self, adjustment: u64, expected: Vec<types::ControlValue>, within_s: Option<u32>) {
        self.provider.adjusting(adjustment, expected, within_s);
    }

    fn failed(&mut self, adjustment: u64, reason: String) {
        self.provider.unadjusted(adjustment, &shortened(&reason));
    }
}

impl maps::Host for Guest {
    fn offer(&mut self, plans: Vec<maps::Plan>) -> Result<(), maps::Refusal> {
        self.provider().map_err(|_| maps::Refusal::NotAllowed)?.draw(plans)
    }

    fn place(&mut self, device: String, marks: Vec<maps::Mark>) {
        if let Ok(provider) = self.provider() {
            provider.place(&device, marks);
        }
    }
}

impl Guest {
    fn provider(&self) -> Result<&Provider, provider::Refusal> {
        if self.grant.permissions.provide() { Ok(&self.provider) } else { Err(provider::Refusal::NotAllowed) }
    }

    /// Le courtier, si ces sujets sont permis.
    fn broker(&self, asked: String) -> Result<(&Connection, Filter), mqtt::Refusal> {
        let asked = Filter::try_from(asked).map_err(|_| mqtt::Refusal::Invalid)?;
        if !self.grant.permissions.mqtt().iter().any(|accepted| accepted.covers(&asked)) {
            return Err(mqtt::Refusal::NotAllowed);
        }
        let broker =
            self.connections.broker.as_ref().filter(|broker| broker.is_online()).ok_or(mqtt::Refusal::Offline)?;
        Ok((broker, asked))
    }
}

impl mqtt::Host for Guest {
    fn subscribe(&mut self, filter: String) -> Result<(), mqtt::Refusal> {
        let (broker, filter) = self.broker(filter)?;
        if broker.subscribe(filter) { Ok(()) } else { Err(mqtt::Refusal::TooMany) }
    }

    fn publish(&mut self, topic: String, payload: Vec<u8>) -> Result<(), mqtt::Refusal> {
        if payload.len() > MAX_PAYLOAD || !self.published.spend() {
            return Err(mqtt::Refusal::TooMany);
        }
        let (broker, topic) = self.broker(topic)?;
        if !topic.is_topic() {
            return Err(mqtt::Refusal::Invalid);
        }
        if broker.publish(topic, payload) { Ok(()) } else { Err(mqtt::Refusal::TooMany) }
    }
}

impl matter::Host for Guest {
    fn send(&mut self, message: String) -> Result<(), matter::Refusal> {
        if !self.grant.permissions.matter() {
            return Err(matter::Refusal::NotAllowed);
        }
        let server =
            self.connections.matter.as_ref().filter(|server| server.is_online()).ok_or(matter::Refusal::Offline)?;
        let fits = message.len() <= MAX_PAYLOAD && self.published.spend();
        if fits && server.send(message) { Ok(()) } else { Err(matter::Refusal::TooMany) }
    }
}

impl esphome::Host for Guest {
    fn send(&mut self, board: String, kind: u32, payload: Vec<u8>) -> Result<(), esphome::Refusal> {
        let boards = self.connections.esphome.as_ref().ok_or(esphome::Refusal::NotAllowed)?;
        if !boards.is_online(&board) {
            return Err(esphome::Refusal::Offline);
        }
        let fits = payload.len() <= MAX_SENT && self.published.spend();
        if fits && boards.send(&board, (kind, payload)) { Ok(()) } else { Err(esphome::Refusal::TooMany) }
    }
}

impl Guest {
    /// Les appareils locaux, si ce port est permis.
    fn peers(&mut self, port: u16) -> Result<&mut PeersConnection, peers::Refusal> {
        let permitted = self.grant.permissions.local().is_some_and(|local| local.reaches(port));
        self.connections.peers.as_mut().filter(|_| permitted).ok_or(peers::Refusal::NotAllowed)
    }
}

impl peers::Host for Guest {
    fn open(&mut self, line: types::PeerLine) -> Result<(), peers::Refusal> {
        let peers = self.peers(line.port)?;
        if !peers.knows(&line.peer) {
            return Err(peers::Refusal::Unknown);
        }
        if !self.published.spend() {
            return Err(peers::Refusal::TooMany);
        }
        let way = self.grant.permissions.local().map(|local| Way::new(local, line.port));
        let way = way.ok_or(peers::Refusal::NotAllowed)?;
        if self.peers(line.port)?.open(line, way) { Ok(()) } else { Err(peers::Refusal::Unknown) }
    }

    fn send(&mut self, line: types::PeerLine, data: Vec<u8>) -> Result<(), peers::Refusal> {
        let peers = self.peers(line.port)?;
        if !peers.knows(&line.peer) {
            return Err(peers::Refusal::Unknown);
        }
        if !peers.is_open(&line) {
            return Err(peers::Refusal::Offline);
        }
        let fits = data.len() <= MAX_PAYLOAD && self.published.spend();
        if fits && self.peers(line.port)?.send(line, data) { Ok(()) } else { Err(peers::Refusal::TooMany) }
    }

    fn close(&mut self, line: types::PeerLine) {
        if let Ok(peers) = self.peers(line.port) {
            peers.close(line);
        }
    }

    fn wake(&mut self, peer: String, hardware: Vec<u8>) -> Result<(), peers::Refusal> {
        let permitted = self.grant.permissions.local().is_some_and(Local::wake);
        let peers = self.connections.peers.as_ref().filter(|_| permitted).ok_or(peers::Refusal::NotAllowed)?;
        if !peers.knows(&peer) {
            return Err(peers::Refusal::Unknown);
        }
        let hardware = Hardware::try_from(hardware.as_slice()).map_err(|_| peers::Refusal::Unknown)?;
        if !self.published.spend() {
            return Err(peers::Refusal::TooMany);
        }
        peers.wake(&peer, hardware);
        Ok(())
    }

    fn identity(&mut self) -> Vec<u8> {
        self.connections.peers.as_ref().map(PeersConnection::certificate).unwrap_or_default()
    }
}

impl From<Unsent> for bluetooth::Refusal {
    fn from(unsent: Unsent) -> Self {
        match unsent {
            Unsent::Unknown => Self::Unknown,
            Unsent::Offline => Self::Offline,
            Unsent::Busy => Self::Busy,
        }
    }
}

impl Guest {
    /// Les appareils Bluetooth, si ce n'est pas trop souvent.
    fn bluetooth(&mut self) -> Result<&mut BluetoothConnection, bluetooth::Refusal> {
        let devices = self.connections.bluetooth.as_mut().ok_or(bluetooth::Refusal::NotAllowed)?;
        if self.published.spend() { Ok(devices) } else { Err(bluetooth::Refusal::TooMany) }
    }
}

impl bluetooth::Host for Guest {
    fn open(&mut self, peer: String) -> Result<(), bluetooth::Refusal> {
        let nearby = self.grant.permissions.bluetooth().cloned().ok_or(bluetooth::Refusal::NotAllowed)?;
        Ok(self.bluetooth()?.open(peer, &nearby)?)
    }

    fn close(&mut self, peer: String) {
        if let Some(devices) = &mut self.connections.bluetooth {
            devices.close(&peer);
        }
    }

    fn read(&mut self, peer: String, characteristic: String) -> Result<(), bluetooth::Refusal> {
        Ok(self.bluetooth()?.read(&peer, characteristic)?)
    }

    fn write(&mut self, peer: String, characteristic: String, data: Vec<u8>) -> Result<(), bluetooth::Refusal> {
        if data.len() > MAX_VALUE {
            return Err(bluetooth::Refusal::TooMany);
        }
        Ok(self.bluetooth()?.write(&peer, characteristic, data)?)
    }
}

impl tunnel::Host for Guest {
    fn opened(&mut self, exposure: u64, route: tunnel::Route) {
        self.exposings.answer(exposure, route.try_into());
    }

    fn failed(&mut self, exposure: u64, reason: tunnel::Failure) {
        self.exposings.answer(exposure, Err(reason.into()));
    }
}

impl live::Host for Guest {
    fn offer(&mut self, cameras: Vec<String>) -> Result<(), live::Refusal> {
        if self.grant.permissions.live().is_empty() || !self.grant.permissions.provide() {
            return Err(live::Refusal::NotAllowed);
        }
        self.provider.show(&cameras)
    }

    fn ready(&mut self, viewing: u64, servers: Vec<live::IceServer>) {
        self.viewings.ready(viewing, servers);
    }

    fn tell(&mut self, viewing: u64, signal: types::Signal) {
        self.viewings.signal(viewing, signal);
    }

    fn failed(&mut self, viewing: u64, reason: String) {
        self.viewings.fail(viewing, shortened(&reason));
    }
}

impl automation::Host for Guest {
    fn tell(&mut self, message: String) -> Result<(), automation::Refusal> {
        let rules = self.connections.rules.as_ref().ok_or(automation::Refusal::NotAllowed)?;
        if message.len() > MAX_WISH || !self.told.spend() {
            return Err(automation::Refusal::TooMany);
        }
        rules.heard(message).map_err(|Unreadable| automation::Refusal::Invalid)
    }

    fn wake_in_ms(&mut self, milliseconds: u32) {
        if self.connections.rules.is_some() {
            self.wake = Some(Instant::now() + Duration::from_millis(milliseconds.into()).max(SHORTEST_WAKE));
        }
    }
}

impl history::Host for Guest {
    async fn measures(
        &mut self,
        device: String,
        capability: types::Capability,
        start_s: i64,
        end_s: i64,
        step_s: u32,
    ) -> Result<Vec<history::Point>, history::Refusal> {
        let device = DeviceId::new(device).map_err(|_| history::Refusal::NotAllowed)?;
        let measured = [Capability::Temperature, Capability::Humidity, Capability::Consumption];
        let capability = measured
            .into_iter()
            .find(|&one| types::Capability::from(one) == capability)
            .ok_or(history::Refusal::Invalid)?;
        if !self.grant.permissions.history() || !self.grant.may_read(&device, capability) {
            return Err(history::Refusal::NotAllowed);
        }
        let step = i64::from(step_s);
        let length = end_s.checked_sub(start_s).filter(|&length| length > 0).ok_or(history::Refusal::Invalid)?;
        if step_s < MIN_STEP_S || length / step > MAX_POINTS {
            return Err(history::Refusal::Invalid);
        }
        let points = self.house.measures(device, capability, start_s..end_s, step).await;
        let points = points.map_err(|HistoryError| history::Refusal::Unavailable)?;
        Ok(points
            .into_iter()
            .map(|Measure { at_s, low, mean, high }| history::Point { at_s, low, mean, high })
            .collect())
    }

    async fn energy(&mut self, edges: Vec<i64>) -> Result<Vec<history::Used>, history::Refusal> {
        let permissions = &self.grant.permissions;
        if !permissions.history() || !permissions.read().contains(&Capability::Consumption) {
            return Err(history::Refusal::NotAllowed);
        }
        if !(2..=MAX_EDGES).contains(&edges.len()) || !edges.is_sorted_by(|a, b| a < b) {
            return Err(history::Refusal::Invalid);
        }
        let all = self.house.energy(edges).await.map_err(|HistoryError| history::Refusal::Unavailable)?;
        let own = all.into_iter().filter(|used| self.grant.includes(&used.device));
        Ok(own.map(|Used { device, joules }| history::Used { device: device.into(), joules }).collect())
    }
}

impl clock::Host for Guest {
    fn local(&mut self, at_s: i64, zone: String) -> Option<clock::Moment> {
        crate::clock::local(at_s, &zone)
    }

    fn day_start(&mut self, year: i16, month: i32, day: i32, zone: String) -> Option<i64> {
        crate::clock::day_start(year, month, day, &zone)
    }
}

impl screens::Host for Guest {
    fn answer(&mut self, visit: u64, page: screens::Page) -> Result<(), screens::Refusal> {
        self.visits.answer(visit, page)
    }
}

impl cards::Host for Guest {
    fn show(&mut self, cards: Vec<cards::Card>) -> Result<(), cards::Refusal> {
        self.house.show(crate::cards::checked(cards)?);
        Ok(())
    }
}

impl host::Host for Guest {
    fn log(&mut self, level: host::Level, message: String) {
        if !self.lines.spend() {
            return;
        }
        let message = shortened(&message);
        match level {
            host::Level::Info => tracing::info!(extension = %self.label, "{message}"),
            host::Level::Warning => tracing::warn!(extension = %self.label, "{message}"),
            host::Level::Error => tracing::error!(extension = %self.label, "{message}"),
        }
    }

    fn saved(&mut self) -> Vec<u8> {
        self.house.saved()
    }

    fn save(&mut self, data: Vec<u8>) -> bool {
        let fits = data.len() <= MAX_SAVED;
        if fits {
            self.house.save(data);
        }
        fits
    }

    fn wake_in(&mut self, seconds: u32) {
        // Un réveil sans délai ferait tourner l'extension sans fin.
        self.wake = Some(Instant::now() + Duration::from_secs(seconds.max(1).into()));
    }
}

/// Un texte d'une extension, sans retour à la ligne qui imiterait une autre ligne du journal.
fn shortened(text: &str) -> String {
    text.chars().take(MAX_LINE).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Un nombre d'actions par minute.
struct Budget {
    most: u32,
    left: u32,
    since: Instant,
}

impl Budget {
    fn new(most: u32) -> Self {
        Self { most, left: most, since: Instant::now() }
    }

    fn spend(&mut self) -> bool {
        if self.since.elapsed() >= MINUTE {
            *self = Self::new(self.most);
        }
        let allowed = self.left > 0;
        self.left = self.left.saturating_sub(1);
        allowed
    }
}

/// Fait avancer le temps des extensions, seulement pendant que l'une travaille :
/// une maison au repos ne réveille pas le processeur.
///
/// Un fil à part, car une extension peut occuper tous ceux du serveur.
struct Pulse {
    working: Mutex<usize>,
    changed: Condvar,
}

impl Pulse {
    fn start(engine: Engine) -> Arc<Self> {
        let pulse = Arc::new(Self { working: Mutex::new(0), changed: Condvar::new() });
        let weak = Arc::downgrade(&pulse);
        std::thread::spawn(move || {
            while Self::wait(&weak) {
                std::thread::sleep(BEAT);
                engine.increment_epoch();
            }
        });
        pulse
    }

    /// Attend du travail, ou rend `false` quand le moteur n'existe plus.
    fn wait(pulse: &Weak<Self>) -> bool {
        let Some(pulse) = pulse.upgrade() else { return false };
        let working = pulse.working();
        if *working > 0 {
            return true;
        }
        // Le délai laisse voir la fin du moteur.
        let waited = pulse.changed.wait_timeout_while(working, MINUTE, |working| *working == 0);
        drop(waited.unwrap_or_else(PoisonError::into_inner));
        true
    }

    fn beat(self: &Arc<Self>) -> Beating {
        *self.working() += 1;
        self.changed.notify_one();
        Beating(Arc::clone(self))
    }

    fn working(&self) -> MutexGuard<'_, usize> {
        self.working.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Une extension travaille tant que cette valeur existe.
struct Beating(Arc<Pulse>);

impl Drop for Beating {
    fn drop(&mut self) {
        *self.0.working() -= 1;
    }
}
