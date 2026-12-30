//! Les extensions installées : leur sauvegarde, l'accord donné et leur vie.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use rusty_home_extension::{
    Author, Broker, Card, CardId, Courier, Devices, Extension, ExtensionId, Failure, Gathered, Grant, Health,
    HistoryError, House, Kept, LoadError, Manifest, MatterServer, Measure, Permissions, Program, Refusal, Rules,
    Runtime, Screen, SeenDevice, SeenRoom, Setup, Used, Visitor,
};
use rusty_home_link::Update;
use rusty_home_model::{Capability, Command, Device, DeviceId, DeviceStates, Event};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

use crate::Hub;
use crate::automations::Seat;
use crate::history::recorded;
use crate::hub::{Source, World};
use crate::store::{Store, StoreError};

const MAX_EXTENSIONS: usize = 30;
/// Les extensions livrées, avec ce qu'elles relient. Aucune autre ne peut prendre leur nom.
const SHIPPED: [(&str, Option<Source>); 5] = [
    // En premier : elle doit voir arriver les appareils.
    ("automation", None),
    ("zigbee", Some(Source::Zigbee)),
    ("matter", Some(Source::Matter)),
    ("energy", None),
    ("history", None),
];
/// Commandes d'une extension en attente d'envoi : toutes celles permises en une
/// minute, pour qu'une grande maison ferme tous ses volets d'un coup.
const QUEUE: usize = 60;
/// Temps entre deux écritures de la mémoire d'une extension, pour ménager la carte SD.
const SAVE_GAP: Duration = Duration::from_secs(10);

/// Ce que le serveur donne aux extensions.
#[derive(Debug, Default)]
pub struct Site {
    /// Le courtier MQTT de la maison. Sans lui, l'extension Zigbee reste absente.
    pub broker: Option<Broker>,
    /// Le serveur Matter de la maison. Sans lui, l'extension Matter reste absente.
    pub matter: Option<MatterServer>,
    /// Le dossier des extensions livrées avec Rusty Home.
    pub shipped: PathBuf,
    /// Où garder les extensions compilées.
    pub kept: Option<Kept>,
}

/// Ce qu'une extension garde d'un démarrage à l'autre.
type Memory = Arc<watch::Sender<Vec<u8>>>;

/// Temps entre deux envois des cartes aux écrans, même si une extension s'emballe.
const SHOW_GAP: Duration = Duration::from_millis(500);

/// Les cartes d'une extension en marche.
type Shelf = Arc<Mutex<Vec<Card>>>;

/// Une carte et l'extension qui la montre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Carried {
    extension: ExtensionId,
    /// Le nom de l'extension, écrit sur la carte : elle ne peut pas se faire passer pour la maison.
    name: String,
    #[serde(flatten)]
    card: Card,
}

/// Un écran et l'extension qui le décrit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CarriedScreen {
    extension: ExtensionId,
    /// Le nom de l'extension, écrit sur l'écran si elle n'est pas livrée avec Rusty Home.
    name: String,
    shipped: bool,
    #[serde(flatten)]
    screen: Screen,
}

/// Le choix d'un administrateur.
#[derive(Debug, Deserialize)]
pub(crate) struct Choice {
    /// Les permissions doivent être celles de la fiche : c'est ce que la personne a lu.
    #[serde(flatten)]
    grant: Grant,
    enabled: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ExtensionRefused {
    #[error("Cette extension n'est pas installée.")]
    Unknown,
    #[error("Ce nom est réservé à une extension livrée avec Rusty Home.")]
    Reserved,
    #[error("Cette extension est livrée avec Rusty Home. Elle s'arrête, mais ne se retire pas.")]
    Shipped,
    #[error("Cette extension demande d'autres permissions que celles acceptées. Relis-les.")]
    Outdated,
    #[error(
        "Cette version n'est pas signée par l'auteur de celle installée. Demande-lui le bon fichier, ou retire d'abord l'extension."
    )]
    OtherAuthor,
    #[error("Il y a déjà {MAX_EXTENSIONS} extensions. Retires-en une d'abord.")]
    TooMany,
    #[error("Installation refusée : {0}.")]
    Load(#[from] LoadError),
    #[error("Cette carte a changé. Regarde-la de nouveau.")]
    CardGone,
    #[error("« {0} » exécute déjà les automatisations. Arrête-la d'abord.")]
    Automated(String),
    #[error("Cette extension est trop occupée. Réessaie dans un instant.")]
    Busy,
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

/// Où en est une extension.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Status {
    /// Ses permissions attendent un accord.
    ToAccept,
    /// Un administrateur l'a arrêtée.
    Stopped,
    Starting,
    Running,
    /// Elle est tombée, et sera relancée après ce délai.
    Fallen {
        reason: String,
        retry_s: u64,
    },
}

/// Une extension telle qu'un administrateur la voit.
#[derive(Debug, Serialize)]
pub(crate) struct Shown {
    #[serde(flatten)]
    manifest: Manifest,
    /// L'empreinte de son auteur, ou rien si elle n'est pas signée.
    author: Option<Author>,
    /// L'accord donné, peut-être à une version plus ancienne.
    granted: Option<Grant>,
    enabled: bool,
    /// Livrée avec Rusty Home : elle ne se retire pas et se met à jour avec lui.
    shipped: bool,
    #[serde(flatten)]
    status: Status,
}

struct Installed {
    program: Program,
    granted: Option<Grant>,
    enabled: bool,
    memory: Memory,
    cards: Shelf,
    /// Absente si elle est arrêtée ou attend un accord.
    running: Option<Extension>,
}

impl Installed {
    fn shown(&self) -> Shown {
        let status = match &self.running {
            Some(extension) => match &*extension.health().borrow() {
                Health::Starting => Status::Starting,
                Health::Running => Status::Running,
                Health::Waiting { failure, delay } => {
                    // Le détail d'un plantage est pour l'auteur : il reste dans le journal.
                    let reason = match failure {
                        Failure::Crashed(_) => "elle a planté".into(),
                        failure => failure.to_string(),
                    };
                    Status::Fallen { reason, retry_s: delay.as_secs() }
                }
            },
            None if self.accepted() => Status::Stopped,
            None => Status::ToAccept,
        };
        Shown {
            manifest: self.program.manifest().clone(),
            author: self.program.author(),
            granted: self.granted.clone(),
            enabled: self.enabled,
            shipped: is_shipped(self.program.manifest().id().as_str()),
            status,
        }
    }

    fn automates(&self) -> bool {
        self.program.manifest().permissions().automation()
    }

    fn accepted(&self) -> bool {
        let asked: &Permissions = self.program.manifest().permissions();
        self.granted.as_ref().is_some_and(|granted| asked.within(&granted.permissions))
    }
}

#[derive(Default)]
pub(crate) struct Extensions {
    all: Mutex<BTreeMap<ExtensionId, Installed>>,
    /// Créé à la première extension : une maison sans extension n'en paie rien.
    runtime: Mutex<Option<Runtime>>,
    /// Un seul changement à la fois.
    changing: tokio::sync::Mutex<()>,
    /// Annonce que des cartes ont changé.
    cards: watch::Sender<()>,
    site: Site,
}

impl Site {
    /// La maison utilise ce que cette extension livrée relie.
    fn uses(&self, source: Option<&Source>) -> bool {
        match source {
            Some(Source::Zigbee) => self.broker.is_some(),
            Some(Source::Matter) => self.matter.is_some(),
            // Un essai sans dossier n'a pas d'extension livrée.
            Some(Source::Extension(_)) | None => !self.shipped.as_os_str().is_empty(),
        }
    }
}

fn is_shipped(id: &str) -> bool {
    SHIPPED.iter().any(|(name, _)| *name == id)
}

impl From<&ExtensionId> for Source {
    fn from(id: &ExtensionId) -> Self {
        let shipped = SHIPPED.into_iter().find(|(name, _)| *name == id.as_str());
        shipped.and_then(|(_, source)| source).unwrap_or_else(|| Self::Extension(id.clone()))
    }
}

impl Extensions {
    pub(crate) fn new(site: Site) -> Self {
        Self { site, ..Self::default() }
    }

    /// De quoi commander les appareils d'une extension en marche.
    pub(crate) fn courier(&self, source: &Source) -> Option<Courier> {
        let all = self.all();
        let (_, installed) = all.iter().find(|(id, _)| Source::from(*id) == *source)?;
        installed.running.as_ref()?.courier()
    }

    /// Transmet un évènement à qui peut le connaître, sans attendre.
    pub(crate) fn notify(&self, event: &Event) {
        for installed in self.all().values() {
            if let Some(extension) = &installed.running {
                extension.notify(event);
            }
        }
    }

    pub(crate) fn list(&self) -> Vec<Shown> {
        self.all().values().map(Installed::shown).collect()
    }

    /// Les cartes montrées par toutes les extensions.
    fn carried(&self) -> Vec<Carried> {
        let all = self.all();
        let cards = all.iter().flat_map(|(id, installed)| {
            let name = installed.program.manifest().name();
            let own = shelf(&installed.cards).clone();
            own.into_iter().map(move |card| Carried { extension: id.clone(), name: name.to_owned(), card })
        });
        cards.collect()
    }

    /// Les écrans des extensions en marche.
    fn screens(&self) -> Vec<CarriedScreen> {
        let all = self.all();
        let running = all.iter().filter(|(_, installed)| installed.running.is_some());
        let screens = running.flat_map(|(id, installed)| {
            let manifest = installed.program.manifest();
            manifest.screens().iter().map(move |screen| CarriedScreen {
                extension: id.clone(),
                name: manifest.name().to_owned(),
                shipped: is_shipped(id.as_str()),
                screen: screen.clone(),
            })
        });
        screens.collect()
    }

    /// Une extension en marche exécute les automatisations.
    pub(crate) fn automates(&self) -> bool {
        self.all().values().any(|installed| installed.running.is_some() && installed.automates())
    }

    /// De quoi demander un écran, s'il existe et que son extension est en marche.
    pub(crate) fn visitor(&self, id: &ExtensionId, screen: &CardId) -> Option<Visitor> {
        let all = self.all();
        let installed = all.get(id)?;
        let known = installed.program.manifest().screens().iter().any(|known| known.id == *screen);
        installed.running.as_ref().filter(|_| known).map(Extension::visitor)
    }

    /// Transmet un appui sur un bouton que les écrans montrent encore.
    pub(crate) fn tap(&self, id: &ExtensionId, card: CardId, button: CardId) -> Result<(), ExtensionRefused> {
        let all = self.all();
        let installed = all.get(id).ok_or(ExtensionRefused::CardGone)?;
        let extension = installed.running.as_ref().ok_or(ExtensionRefused::CardGone)?;
        if !shelf(&installed.cards).iter().any(|known| *known.id() == card && known.has_button(&button)) {
            return Err(ExtensionRefused::CardGone);
        }
        if extension.tap(card, button) { Ok(()) } else { Err(ExtensionRefused::Busy) }
    }

    fn runtime(&self) -> Result<Runtime, LoadError> {
        let mut runtime = self.runtime.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(runtime) = &*runtime {
            return Ok(runtime.clone());
        }
        Ok(runtime.insert(Runtime::new(self.site.kept.clone())?).clone())
    }

    fn all(&self) -> MutexGuard<'_, BTreeMap<ExtensionId, Installed>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn shelf(cards: &Shelf) -> MutexGuard<'_, Vec<Card>> {
    cards.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    /// Installe une extension, ou remplace sa version. Elle ne démarre que si
    /// l'accord déjà donné couvre tout ce qu'elle demande.
    pub(crate) async fn install(self: &Arc<Self>, written: Vec<u8>) -> Result<Shown, ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let program = self.extensions.runtime()?.load(written.clone()).await?;
        let id = program.manifest().id().clone();
        if is_shipped(id.as_str()) {
            return Err(ExtensionRefused::Reserved);
        }
        let known = {
            let all = self.extensions.all();
            match all.get(&id) {
                // Une première signature est acceptée : rien ne la contredit.
                Some(known) if known.program.author().is_some() && known.program.author() != program.author() => {
                    return Err(ExtensionRefused::OtherAuthor);
                }
                Some(known) => Some((known.granted.clone(), known.enabled, Arc::clone(&known.memory))),
                None if all.len() >= MAX_EXTENSIONS => return Err(ExtensionRefused::TooMany),
                None => None,
            }
        };
        self.store().save_extension(&id, written).await?;
        let (granted, enabled, memory) = known.unwrap_or_else(|| (None, false, self.remember(&id, Vec::new())));
        self.settle(id, program, granted, enabled, memory).map_err(Into::into)
    }

    /// Accepte les permissions d'une extension, choisit ses appareils et la
    /// démarre ou l'arrête.
    pub(crate) async fn choose(self: &Arc<Self>, id: &ExtensionId, choice: Choice) -> Result<Shown, ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let (program, memory) = {
            let all = self.extensions.all();
            let known = all.get(id).ok_or(ExtensionRefused::Unknown)?;
            (known.program.clone(), Arc::clone(&known.memory))
        };
        let Choice { grant, enabled } = choice;
        if grant.permissions != *program.manifest().permissions() {
            return Err(ExtensionRefused::Outdated);
        }
        if enabled && grant.permissions.automation() {
            let all = self.extensions.all();
            let other = all.iter().find(|(other, known)| *other != id && known.enabled && known.automates());
            if let Some((_, other)) = other {
                return Err(ExtensionRefused::Automated(other.program.manifest().name().to_owned()));
            }
        }
        self.store().save_choice(id, &grant, enabled).await?;
        self.settle(id.clone(), program, Some(grant), enabled, memory).map_err(Into::into)
    }

    pub(crate) async fn uninstall(&self, id: &ExtensionId) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        if is_shipped(id.as_str()) {
            return Err(ExtensionRefused::Shipped);
        }
        if !self.extensions.all().contains_key(id) {
            return Err(ExtensionRefused::Unknown);
        }
        self.store().remove_extension(id).await?;
        self.stop(id);
        self.supplied(&id.into(), false);
        self.extensions.cards.send_replace(());
        Ok(())
    }

    /// Garde la mémoire d'une extension sur le disque, jusqu'à son retrait.
    fn remember(&self, id: &ExtensionId, data: Vec<u8>) -> Memory {
        let (memory, changed) = watch::channel(data);
        tokio::spawn(save_memory(Arc::clone(self.store()), id.clone(), changed));
        Arc::new(memory)
    }

    /// Arrête une extension, et l'oublie jusqu'à son prochain démarrage.
    fn stop(&self, id: &ExtensionId) {
        let stopped = self.extensions.all().remove(id);
        // Hors du verrou : l'extension peut être en train d'annoncer un
        // changement, et son arrêt attend qu'elle ait fini.
        drop(stopped);
    }

    /// Met une extension à sa place, en marche si elle peut l'être.
    fn settle(
        self: &Arc<Self>,
        id: ExtensionId,
        program: Program,
        granted: Option<Grant>,
        enabled: bool,
        memory: Memory,
    ) -> Result<Shown, LoadError> {
        let runtime = self.extensions.runtime()?;
        let source = Source::from(&id);
        // L'ancienne s'arrête avant que la nouvelle démarre.
        self.stop(&id);
        let provides = |grant: &Grant| grant.permissions.provide() && program.manifest().permissions().provide();
        let starts = enabled && granted.as_ref().is_some_and(provides);
        self.supplied(&source, starts);
        let mut all = self.extensions.all();
        // Un ancien programme qui finit son dernier geste garde ses propres cartes, que personne ne montre.
        let cards = Shelf::default();
        let running = granted.clone().filter(|_| enabled).and_then(|grant| {
            let (orders, received) = mpsc::channel(QUEUE);
            tokio::spawn(follow_orders(Arc::downgrade(self), id.clone(), received));
            let house = Arc::new(Residence {
                hub: Arc::downgrade(self),
                orders,
                memory: Arc::clone(&memory),
                cards: Arc::clone(&cards),
                source,
            });
            let prefix = if is_shipped(id.as_str()) { String::new() } else { format!("{}:", id.as_str()) };
            let Site { broker, matter, .. } = &self.extensions.site;
            let rules: Arc<dyn Rules> = Arc::new(Seat(Arc::downgrade(self)));
            let setup = Setup { grant, broker: broker.clone(), matter: matter.clone(), rules: Some(rules), prefix };
            Extension::spawn(runtime, program.clone(), setup, house)
        });
        let installed = Installed { program, granted, enabled, memory, cards, running };
        let shown = installed.shown();
        all.insert(id, installed);
        self.extensions.cards.send_replace(());
        Ok(shown)
    }
}

/// Envoie les cartes aux écrans quand elles changent.
async fn follow_cards(hub: Weak<Hub>, mut changed: watch::Receiver<()>) {
    while changed.changed().await.is_ok() {
        {
            let Some(hub) = hub.upgrade() else { return };
            let extensions = &hub.extensions;
            hub.show(extensions.carried(), extensions.screens(), extensions.automates());
        }
        sleep(SHOW_GAP).await;
    }
}

/// Reprend les extensions installées. Une seule illisible n'arrête pas les autres.
pub(crate) async fn start_extensions(hub: Weak<Hub>) {
    let Some(hub) = hub.upgrade() else { return };
    tokio::spawn(follow_cards(Arc::downgrade(&hub), hub.extensions.cards.subscribe()));
    // Personne n'installe pendant ce temps : la liste serait incomplète.
    let _changing = hub.extensions.changing.lock().await;
    let stored = match hub.store().extensions().await {
        Ok(stored) => stored,
        Err(error) => return tracing::error!(%error, "extensions illisibles, aucune ne démarre"),
    };
    for (name, _) in SHIPPED.iter().filter(|(_, source)| hub.extensions.site.uses(source.as_ref())) {
        if let Err(reason) = start_shipped(&hub, name, &stored).await {
            tracing::error!(extension = name, reason, "extension livrée absente");
        }
    }
    for id in stored.into_iter().filter(|id| !is_shipped(id)) {
        let restored = async {
            let (written, granted, enabled, data) = hub.store().extension(id.clone()).await?;
            let program = hub.extensions.runtime()?.load(written).await?;
            let id = program.manifest().id().clone();
            let memory = hub.remember(&id, data);
            hub.settle(id, program, granted, enabled, memory).map_err(ExtensionRefused::from)
        };
        if let Err(error) = restored.await {
            tracing::error!(extension = id, %error, "extension ignorée");
        }
    }
}

/// Démarre une extension livrée, déjà acceptée avec Rusty Home. Son programme
/// reste dans son dossier : seuls le choix de l'arrêter et sa mémoire sont
/// enregistrés.
async fn start_shipped(hub: &Arc<Hub>, name: &str, stored: &[String]) -> Result<(), String> {
    let path = hub.extensions.site.shipped.join(name).with_extension("wasm");
    let written = tokio::fs::read(&path).await.map_err(|error| format!("{} : {error}", path.display()))?;
    let started = async {
        let program = hub.extensions.runtime()?.load(written).await?;
        let id = program.manifest().id().clone();
        let grant = Grant { permissions: program.manifest().permissions().clone(), devices: Devices::All };
        let (enabled, data) = if stored.iter().any(|known| known == id.as_str()) {
            let (_, _, enabled, data) = hub.store().extension(id.as_str().to_owned()).await?;
            (enabled, data)
        } else {
            hub.store().save_extension(&id, Vec::new()).await?;
            hub.store().save_choice(&id, &grant, true).await?;
            (true, Vec::new())
        };
        let memory = hub.remember(&id, data);
        hub.settle(id, program, Some(grant), enabled, memory).map_err(ExtensionRefused::from)
    };
    started.await.map(drop).map_err(|error| error.to_string())
}

/// Envoie les commandes d'une extension, jusqu'à son arrêt.
async fn follow_orders(hub: Weak<Hub>, id: ExtensionId, mut orders: mpsc::Receiver<(DeviceId, Command)>) {
    while let Some((device, command)) = orders.recv().await {
        let Some(hub) = hub.upgrade() else { return };
        if let Err(reason) = hub.command(device, command, None).await {
            tracing::warn!(extension = id.as_str(), reason, "commande d'une extension refusée");
        }
    }
}

/// Écrit la mémoire d'une extension à chaque changement, sans la suivre de trop près.
async fn save_memory(store: Arc<Store>, id: ExtensionId, mut memory: watch::Receiver<Vec<u8>>) {
    while memory.changed().await.is_ok() {
        let data = memory.borrow_and_update().clone();
        if let Err(error) = store.save_memory(&id, data).await {
            tracing::error!(extension = id.as_str(), %error, "mémoire d'une extension non enregistrée");
        }
        sleep(SAVE_GAP).await;
        // Retirée entre-temps, l'extension ne laisse rien à celle qui la remplacerait.
        if memory.has_changed().is_err() {
            return;
        }
    }
}

/// La maison, vue par une extension.
struct Residence {
    hub: Weak<Hub>,
    orders: mpsc::Sender<(DeviceId, Command)>,
    memory: Memory,
    cards: Shelf,
    source: Source,
}

fn seen(world: &World, device: &Device) -> SeenDevice {
    let room = device.placement.as_ref().and_then(|placement| {
        world
            .home()
            .rooms()
            .find(|room| room.id == placement.room)
            .map(|room| SeenRoom { id: room.id.clone(), name: room.name.clone() })
    });
    let capabilities = device.capabilities.iter().copied().collect();
    SeenDevice { id: device.id.clone(), name: device.name.clone(), room, capabilities }
}

fn unread(error: StoreError) -> HistoryError {
    tracing::error!(%error, "historique illisible pour une extension");
    HistoryError
}

impl House for Residence {
    fn devices(&self) -> Vec<SeenDevice> {
        let Some(hub) = self.hub.upgrade() else { return Vec::new() };
        let world = hub.world();
        world.home().devices().map(|device| seen(&world, device)).collect()
    }

    fn device(&self, id: &DeviceId) -> Option<(SeenDevice, DeviceStates)> {
        let hub = self.hub.upgrade()?;
        let world = hub.world();
        let device = seen(&world, world.home().device(id)?);
        Some((device, world.states(id).cloned().unwrap_or_default()))
    }

    fn place(&self) -> Option<(f64, f64)> {
        self.hub.upgrade()?.place().map(|place| place.coordinates())
    }

    fn update(&self, update: Update) {
        if let Some(hub) = self.hub.upgrade() {
            hub.apply(&self.source, update);
        }
    }

    fn saved(&self) -> Vec<u8> {
        self.memory.borrow().clone()
    }

    fn save(&self, data: Vec<u8>) {
        self.memory.send_if_modified(|known| {
            let changed = *known != data;
            *known = data;
            changed
        });
    }

    fn measures(&self, device: DeviceId, capability: Capability, range: Range<i64>, step_s: i64) -> Gathered<Measure> {
        let store = self.hub.upgrade().map(|hub| Arc::clone(hub.store()));
        Box::pin(async move {
            let (store, measure) = store.zip(recorded(capability)).ok_or(HistoryError)?;
            store.measures(device, measure, range, step_s).await.map_err(unread)
        })
    }

    fn energy(&self, edges: Vec<i64>) -> Gathered<Used> {
        let store = self.hub.upgrade().map(|hub| Arc::clone(hub.store()));
        Box::pin(async move { store.ok_or(HistoryError)?.energy(edges).await.map_err(unread) })
    }

    fn show(&self, cards: Vec<Card>) {
        let changed = {
            let mut known = shelf(&self.cards);
            let changed = *known != cards;
            *known = cards;
            changed
        };
        if changed && let Some(hub) = self.hub.upgrade() {
            hub.extensions.cards.send_replace(());
        }
    }

    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal> {
        let hub = self.hub.upgrade().ok_or(Refusal::Busy)?;
        hub.world().accepts(&device, command).map_err(|_| Refusal::Unsupported)?;
        self.orders.try_send((device, command)).map_err(|_| Refusal::Busy)
    }
}

type Stored = (Vec<u8>, Option<Grant>, bool, Vec<u8>);

impl Store {
    async fn extensions(self: &Arc<Self>) -> Result<Vec<String>, StoreError> {
        self.run(|connection| {
            let mut rows = connection.prepare("SELECT id FROM extension ORDER BY id")?;
            let rows = rows.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
    }

    async fn extension(self: &Arc<Self>, id: String) -> Result<Stored, StoreError> {
        self.run(move |connection| {
            let query = "SELECT program, granted, enabled, data FROM extension WHERE id = ?1";
            let (program, granted, enabled, data): (_, Option<String>, _, _) =
                connection.query_row(query, [&id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
            // Un accord illisible est un accord à redonner.
            let granted = granted.and_then(|granted| {
                serde_json::from_str(&granted)
                    .inspect_err(|error| tracing::error!(extension = id, %error, "accord illisible, à redonner"))
                    .ok()
            });
            Ok((program, granted, enabled, data))
        })
        .await
    }

    /// Enregistre un programme sans toucher à l'accord donné.
    async fn save_extension(self: &Arc<Self>, id: &ExtensionId, program: Vec<u8>) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO extension (id, granted, enabled, program) VALUES (?1, NULL, 0, ?2)
                 ON CONFLICT (id) DO UPDATE SET program = excluded.program",
                (id, program),
            )?;
            Ok(())
        })
        .await
    }

    async fn save_choice(self: &Arc<Self>, id: &ExtensionId, grant: &Grant, enabled: bool) -> Result<(), StoreError> {
        let (id, granted) = (id.as_str().to_owned(), serde_json::to_string(grant)?);
        self.run(move |connection| {
            let query = "UPDATE extension SET granted = ?2, enabled = ?3 WHERE id = ?1";
            connection.execute(query, (id, granted, enabled))?;
            Ok(())
        })
        .await
    }

    async fn save_memory(self: &Arc<Self>, id: &ExtensionId, data: Vec<u8>) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.run(move |connection| Ok(connection.execute("UPDATE extension SET data = ?2 WHERE id = ?1", (id, data))?))
            .await?;
        Ok(())
    }

    async fn remove_extension(self: &Arc<Self>, id: &ExtensionId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.run(move |connection| Ok(connection.execute("DELETE FROM extension WHERE id = ?1", [id])?)).await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../extension/tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use axum::extract::ws::Utf8Bytes;
    use rusty_home_extension::SigningKey;
    use rusty_home_model::{Celsius, EventKind, Home, Percent, State};
    use serde_json::json;
    use tokio::time::{sleep, timeout};

    use super::*;

    type Sent = mpsc::Receiver<(DeviceId, Command)>;

    /// Une maison avec ce qu'attend l'extension d'essai.
    fn house(store: &Arc<Store>) -> (Arc<Hub>, Sent) {
        let mut home = Home::default();
        for (id, capability) in
            [("lamp", Capability::Power), ("sensor", Capability::Temperature), ("answer", Capability::Brightness)]
        {
            home.add_device(Device {
                id: DeviceId::new(id).unwrap(),
                name: id.into(),
                placement: None,
                capabilities: BTreeSet::from([capability]),
                thermostat: None,
                actions: BTreeSet::new(),
            })
            .unwrap();
        }
        let (commands, sent) = mpsc::channel(4);
        (Arc::new(Hub::simulated(Arc::clone(store), home, BTreeMap::new(), commands, Site::default()).unwrap().0), sent)
    }

    async fn reaches(hub: &Hub, wanted: &str) {
        let search = async {
            while serde_json::to_value(hub.extensions.list()).unwrap()[0]["status"] != wanted {
                sleep(Duration::from_millis(20)).await;
            }
        };
        assert!(timeout(Duration::from_secs(20), search).await.is_ok(), "{wanted} : {:?}", hub.extensions.list());
    }

    /// Il fait froid : l'extension d'essai allume la lampe.
    async fn works(hub: &Hub, sent: &mut Sent) {
        let cold = EventKind::StateChanged(State::Temperature(Celsius::new(185).unwrap()));
        let event = Event { at_ms: 1, device: DeviceId::new("sensor").unwrap(), kind: cold };
        hub.apply(&Source::Zigbee, Update::Event(event));
        let order = timeout(Duration::from_secs(5), sent.recv()).await.unwrap().unwrap();
        assert_eq!(order, (DeviceId::new("lamp").unwrap(), Command::SetPower(true)));
    }

    /// Attend les prochaines cartes envoyées aux écrans.
    async fn next_cards(messages: &mut tokio::sync::broadcast::Receiver<Utf8Bytes>) -> serde_json::Value {
        let search = async {
            loop {
                let message: serde_json::Value = serde_json::from_str(&messages.recv().await.unwrap()).unwrap();
                if message["type"] == "cards" {
                    return message["cards"].clone();
                }
            }
        };
        timeout(Duration::from_secs(5), search).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "demande la cible wasm32-wasip2"]
    async fn an_extension_runs_once_accepted_and_survives_a_restart() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let (hub, mut sent) = house(&store);
        let guest = support::guest();
        let shown = hub.install(guest.clone()).await.unwrap();
        assert_eq!((&shown.status, shown.enabled), (&Status::ToAccept, false));
        let id = shown.manifest.id().clone();

        let choice = |permissions, enabled| {
            serde_json::from_value(json!({"permissions": permissions, "devices": "all", "enabled": enabled})).unwrap()
        };
        let asked = json!(shown.manifest.permissions());
        let less = hub.choose(&id, choice(json!({"read": ["temperature"]}), true)).await;
        assert!(matches!(less, Err(ExtensionRefused::Outdated)));
        hub.choose(&id, choice(asked.clone(), true)).await.unwrap();
        reaches(&hub, "running").await;
        let memory = Arc::clone(&hub.extensions.all().get(&id).unwrap().memory);
        memory.send_replace(b"souvenir".to_vec());
        let kept = async || store.extension(id.as_str().into()).await.unwrap().3;
        let written = async {
            while kept().await != b"souvenir" {
                sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(Duration::from_secs(5), written).await.unwrap();
        works(&hub, &mut sent).await;
        drop(hub);

        let (hub, mut sent) = house(&store);
        start_extensions(Arc::downgrade(&hub)).await;
        reaches(&hub, "running").await;
        works(&hub, &mut sent).await;

        // Ses cartes arrivent sur les écrans, et leurs boutons répondent.
        let (_, mut messages) = hub.subscribe();
        let lamp = DeviceId::new("lamp").unwrap();
        hub.apply(
            &Source::Zigbee,
            Update::Event(Event { at_ms: 2, device: lamp, kind: EventKind::ActionTriggered("cards".into()) }),
        );
        let cards = next_cards(&mut messages).await;
        assert_eq!((&cards[0]["name"], &cards[0]["title"]), (&json!("Essai"), &json!("Essai")));
        let snapshot: serde_json::Value = serde_json::from_str(&hub.subscribe().0).unwrap();
        assert_eq!(snapshot["cards"], cards);
        let named = |id: &str| CardId::try_from(id.to_owned()).unwrap();
        assert!(matches!(hub.extensions.tap(&id, named("a"), named("ko")), Err(ExtensionRefused::CardGone)));
        hub.extensions.tap(&id, named("a"), named("ok")).unwrap();
        for expected in [4, 61] {
            let (_, order) = timeout(Duration::from_secs(5), sent.recv()).await.unwrap().unwrap();
            assert_eq!(order, Command::SetBrightness(Percent::new(expected).unwrap()));
        }

        // Une mise à jour garde l'accord, sauf si elle demande autre chose.
        hub.install(support::replaced(&guest, "0.1.0", "0.1.1")).await.unwrap();
        reaches(&hub, "running").await;
        assert_eq!(kept().await, b"souvenir");
        assert_eq!(*hub.extensions.all().get(&id).unwrap().memory.borrow(), b"souvenir");
        let curious = support::replaced(&guest, r#""temperature""#, r#""illuminance""#);
        assert_eq!(hub.install(curious).await.unwrap().status, Status::ToAccept);
        hub.install(guest).await.unwrap();
        reaches(&hub, "running").await;

        // Une fois signée, elle ne change plus d'auteur.
        let key = || SigningKey::read(&SigningKey::generate().unwrap()).unwrap();
        let (mine, other) = (key(), key());
        let unsigned = support::guest();
        let signed = hub.install(mine.sign(&unsigned)).await.unwrap();
        assert_eq!(signed.author, mine.author());
        for foreign in [unsigned.clone(), other.sign(&unsigned)] {
            assert!(matches!(hub.install(foreign).await, Err(ExtensionRefused::OtherAuthor)));
        }
        let mut altered = mine.sign(&unsigned);
        *altered.last_mut().unwrap() ^= 1;
        assert!(matches!(hub.install(altered).await, Err(ExtensionRefused::Load(LoadError::Altered))));
        hub.install(mine.sign(&support::replaced(&unsigned, "0.1.0", "0.1.2"))).await.unwrap();
        reaches(&hub, "running").await;

        assert_eq!(hub.choose(&id, choice(asked, false)).await.unwrap().status, Status::Stopped);
        assert!(hub.extensions.carried().is_empty());
        assert!(matches!(hub.extensions.tap(&id, named("a"), named("ok")), Err(ExtensionRefused::CardGone)));
        hub.uninstall(&id).await.unwrap();
        assert!(hub.extensions.list().is_empty());
        assert!(matches!(hub.uninstall(&id).await, Err(ExtensionRefused::Unknown)));
        assert!(store.extensions().await.unwrap().is_empty());
    }

    /// Deux moteurs lanceraient chaque automatisation deux fois.
    #[tokio::test]
    #[ignore = "demande la cible wasm32-wasip2"]
    async fn a_single_extension_runs_the_automations() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let (hub, _sent) = house(&store);
        let engine = std::fs::read(support::shipped().join("automation.wasm")).unwrap();
        assert!(matches!(hub.install(engine.clone()).await, Err(ExtensionRefused::Reserved)));
        let choice = |enabled| {
            let choice = json!({"permissions": {"automation": true}, "devices": "all", "enabled": enabled});
            serde_json::from_value(choice).unwrap()
        };
        let mut both = Vec::new();
        for name in ["automation1", "automation2"] {
            let (known, other) = (r#""id": "automation","#, format!(r#""id":"{name}","#));
            let shown = hub.install(support::replaced(&engine, known, &other)).await.unwrap();
            both.push(shown.manifest.id().clone());
        }
        assert!(!hub.extensions.automates());
        hub.choose(&both[0], choice(true)).await.unwrap();
        reaches(&hub, "running").await;
        assert!(hub.extensions.automates());
        let refused = hub.choose(&both[1], choice(true)).await;
        assert!(matches!(refused, Err(ExtensionRefused::Automated(name)) if name == "Automatisations"));
        hub.choose(&both[0], choice(false)).await.unwrap();
        hub.choose(&both[1], choice(true)).await.unwrap();
        assert!(hub.extensions.automates());
    }
}
