//! Les extensions installées : leur sauvegarde, l'accord donné et leur vie.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use genkano_extension::{
    Account, Author, Bluetooth, Broker, Card, CardId, Courier, Devices, EsphomeBoards, Exposer, Extension, ExtensionId,
    Failure, Gathered, Grant, Health, HistoryError, House, Kept, LinkedAccount, Linker, LoadError, Manifest,
    MatterServer, Measure, Offer, Permissions, Program, Refusal, Rules, Runtime, Screen, SeenDevice, SeenRoom, Setup,
    Shelves, Translations, Used, Version, Visitor, Watcher,
};
use genkano_link::Update;
use genkano_model::{Capability, Command, Device, DeviceId, DeviceStates, Event};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};

use crate::Hub;
use crate::automations::Seat;
use crate::history::recorded;
use crate::hub::{Source, World};
use crate::online::{AccountState, Accounts};
use crate::peers::{Acquainted, Kinship, Lists};
use crate::store::{Store, StoreError};

const MAX_EXTENSIONS: usize = 30;
/// Les extensions livrées, avec ce qu'elles relient. Aucune autre ne peut prendre leur nom.
const SHIPPED: [(&str, Option<Source>); 7] = [
    // En premier : elle doit voir arriver les appareils.
    ("automation", None),
    ("zigbee", Some(Source::Zigbee)),
    ("matter", Some(Source::Matter)),
    ("esphome", Some(Source::Esphome)),
    ("energy", None),
    ("history", None),
    (CLOUDFLARE, None),
];
/// Elle ne démarre qu'avec un domaine choisi : une maison fermée n'en paie rien.
const CLOUDFLARE: &str = "cloudflare";
/// Commandes d'une extension en attente d'envoi : toutes celles permises en une
/// minute, pour qu'une grande maison ferme tous ses volets d'un coup.
const QUEUE: usize = 60;
/// Temps entre deux écritures de la mémoire d'une extension, pour ménager la carte SD.
const SAVE_GAP: Duration = Duration::from_secs(10);
/// Écritures qui peuvent se suivre sans attendre : la session d'un compte, remplacée à
/// chaque usage par bien des services, ne se perd pas dans une coupure.
const SAVE_BURST: u32 = 10;

/// Ce que le serveur donne aux extensions.
#[derive(Debug, Default)]
pub struct Site {
    /// Le courtier MQTT de la maison. Sans lui, l'extension Zigbee reste absente.
    pub broker: Option<Broker>,
    /// Le serveur Matter de la maison. Sans lui, l'extension Matter reste absente.
    pub matter: Option<MatterServer>,
    /// Le dossier des extensions livrées avec Genkano.
    pub shipped: PathBuf,
    /// Où garder les extensions compilées.
    pub kept: Option<Kept>,
    /// L'adresse du magasin d'extensions, sans barre à la fin.
    pub store: Option<String>,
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
    /// Le nom de l'extension, écrit sur l'écran si elle n'est pas livrée avec Genkano.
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
    #[error("Ce nom est réservé à une extension livrée avec Genkano.")]
    Reserved,
    #[error("Cette extension relie un réseau que cette maison n'utilise pas.")]
    Unused,
    #[error("Cette extension est déjà à jour.")]
    UpToDate,
    #[error("Le magasin ne propose pas cette extension.")]
    NotOffered,
    #[error("Le magasin a retiré cette version. Mets-la à jour, ou retire l'extension.")]
    Withdrawn,
    #[error("Le magasin n'a pas répondu comme prévu. Vérifie la connexion à Internet, ou réessaie plus tard.")]
    NoStore,
    #[error("Le programme reçu n'est pas celui que le magasin annonce. Rien n'est installé.")]
    NotAsOffered,
    #[error("Le programme livré avec Genkano est introuvable.")]
    Missing,
    #[error("Cette extension est livrée avec Genkano. Elle s'arrête, mais ne se retire pas.")]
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
    /// Elle est faite pour une autre version de Genkano : une mise à jour la relance.
    Outdated,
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
    /// Livrée avec Genkano : elle ne se retire pas.
    shipped: bool,
    /// Livrée, mais remplacée par une version plus récente du magasin.
    replaced: bool,
    /// Le magasin a retiré cette version : elle ne démarre plus.
    withdrawn: bool,
    /// Le compte en ligne qu'elle demande, ou rien si elle s'en passe.
    account: Option<AccountState>,
    #[serde(flatten)]
    status: Status,
}

/// Ce qu'une extension garde quand son programme change.
#[derive(Clone)]
struct Standing {
    granted: Option<Grant>,
    enabled: bool,
    memory: Memory,
    /// Une version du magasin a pris la place de celle livrée.
    replaced: bool,
}

struct Installed {
    program: Program,
    standing: Standing,
    cards: Shelf,
    /// Le compte en ligne déjà relié.
    account: Option<LinkedAccount>,
    /// Absente si elle est arrêtée ou attend un accord.
    running: Option<Extension>,
}

impl Installed {
    fn shown(&self, withdrawn: bool) -> Shown {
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
            None if !self.program.is_compatible() => Status::Outdated,
            None if self.accepted() => Status::Stopped,
            None => Status::ToAccept,
        };
        Shown {
            manifest: self.program.manifest().clone(),
            author: self.program.author(),
            granted: self.standing.granted.clone(),
            enabled: self.standing.enabled,
            shipped: is_shipped(self.program.manifest().id().as_str()),
            replaced: self.standing.replaced,
            withdrawn,
            account: self.program.manifest().permissions().account().map(|_| self.account.as_ref().into()),
            status,
        }
    }

    /// Une offre plus récente, ou la seule qui démarre avec cette version de Genkano.
    fn improved_by(&self, offer: &Offer) -> bool {
        !self.program.is_compatible() || offer.newer_than(self.program.manifest().version())
    }

    fn automates(&self) -> bool {
        self.program.manifest().permissions().automation()
    }

    fn accepted(&self) -> bool {
        let asked: &Permissions = self.program.manifest().permissions();
        self.standing.granted.as_ref().is_some_and(|granted| asked.within(&granted.permissions))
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
    /// Les appareils ESPHome, et où les joindre.
    pub(crate) boards: watch::Sender<EsphomeBoards>,
    air: OnceLock<Bluetooth>,
    /// Les appareils confiés à chaque extension.
    pub(crate) peers: Lists,
    /// Les comptes en ligne de chaque extension.
    pub(crate) accounts: Accounts,
    /// La dernière lecture du magasin.
    shelves: Mutex<Option<Shelves>>,
}

impl Site {
    /// La maison utilise ce que cette extension livrée relie.
    fn uses(&self, source: Option<&Source>, boards: &EsphomeBoards) -> bool {
        match source {
            Some(Source::Zigbee) => self.broker.is_some(),
            Some(Source::Matter) => self.matter.is_some(),
            // Elle ne démarre qu'avec un premier appareil.
            Some(Source::Esphome) => !boards.is_empty(),
            // Un essai sans dossier n'a pas d'extension livrée.
            Some(Source::Extension(_)) | None => !self.shipped.as_os_str().is_empty(),
        }
    }

    async fn read_shipped(&self, name: &str) -> Result<Vec<u8>, String> {
        let path = self.shipped.join(name).with_extension("wasm");
        tokio::fs::read(&path).await.map_err(|error| format!("{} : {error}", path.display()))
    }
}

pub(crate) fn is_shipped(id: &str) -> bool {
    SHIPPED.iter().any(|(name, _)| *name == id)
}

impl From<&ExtensionId> for Source {
    fn from(id: &ExtensionId) -> Self {
        let shipped = SHIPPED.into_iter().find(|(name, _)| *name == id.as_str());
        shipped.and_then(|(_, source)| source).unwrap_or_else(|| Self::Extension(id.clone()))
    }
}

impl Extensions {
    pub(crate) fn new(site: Site, boards: EsphomeBoards) -> Self {
        Self { site, boards: watch::Sender::new(boards), ..Self::default() }
    }

    /// De quoi commander les appareils d'une extension en marche.
    pub(crate) fn courier(&self, source: &Source) -> Option<Courier> {
        let all = self.all();
        let (_, installed) = all.iter().find(|(id, _)| Source::from(*id) == *source)?;
        installed.running.as_ref()?.courier()
    }

    /// De quoi voir les caméras d'une extension en marche.
    pub(crate) fn watcher(&self, source: &Source) -> Option<Watcher> {
        let all = self.all();
        let (_, installed) = all.iter().find(|(id, _)| Source::from(*id) == *source)?;
        installed.running.as_ref()?.watcher()
    }

    /// Les appareils qu'une extension en marche sait relier.
    pub(crate) fn kinship(&self, id: &ExtensionId) -> Option<Kinship> {
        let all = self.all();
        let installed = all.get(id).filter(|installed| installed.running.is_some())?;
        Kinship::of(installed.program.manifest().permissions())
    }

    /// Les relais Bluetooth de la maison, suivis à partir de la première demande.
    pub(crate) fn air(&self) -> &Bluetooth {
        self.air.get_or_init(|| Bluetooth::new(self.boards.subscribe()))
    }

    /// Le compte en ligne que demande une extension en marche.
    pub(crate) fn account(&self, id: &ExtensionId) -> Option<Account> {
        let all = self.all();
        let installed = all.get(id).filter(|installed| installed.running.is_some())?;
        installed.program.manifest().permissions().account().cloned()
    }

    /// De quoi faire relier son compte à une extension en marche qui le mène elle-même.
    pub(crate) fn linker(&self, id: &ExtensionId) -> Option<Linker> {
        self.all().get(id)?.running.as_ref()?.linker()
    }

    /// L'extension garde elle-même sa session, même arrêtée.
    pub(crate) fn keeps_account(&self, id: &ExtensionId) -> bool {
        let all = self.all();
        let account = all.get(id).and_then(|installed| installed.program.manifest().permissions().account());
        account.is_some_and(Account::is_own)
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
        self.all().values().map(|installed| installed.shown(self.withdrawn(&installed.program))).collect()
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

    /// Les textes de toutes les extensions dans d'autres langues, même arrêtées : la raison
    /// d'une panne se lit encore.
    fn translations(&self) -> Translations {
        let all = self.all();
        Translations::union(all.values().map(|installed| installed.program.manifest().translations()))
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

    /// L'extension qui ouvre la maison à Internet est en marche.
    pub(crate) fn exposes(&self) -> bool {
        self.exposer().is_some()
    }

    /// Seule l'extension livrée reçoit le jeton d'un administrateur : son nom est réservé.
    fn exposer(&self) -> Option<Exposer> {
        let all = self.all();
        let (_, installed) = all.iter().find(|(id, _)| id.as_str() == CLOUDFLARE)?;
        installed.running.as_ref()?.exposer()
    }

    /// Annonce chaque extension mise en marche ou arrêtée, entre autres.
    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.cards.subscribe()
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

    /// L'adresse du magasin.
    pub(crate) fn address(&self) -> Option<&str> {
        self.site.store.as_deref()
    }

    pub(crate) fn shelves(&self) -> MutexGuard<'_, Option<Shelves>> {
        self.shelves.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Le magasin a retiré ce programme.
    fn withdrawn(&self, program: &Program) -> bool {
        self.shelves().as_ref().is_some_and(|known| known.withdrawn.contains(program.fingerprint()))
    }

    /// La version installée d'une extension, et si cette offre la remplace.
    pub(crate) fn compared(&self, offer: &Offer) -> Option<(String, bool)> {
        let all = self.all();
        let installed = all.get(offer.manifest().id())?;
        Some((installed.program.manifest().version().to_owned(), installed.improved_by(offer)))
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
    /// Installe une extension venue d'un fichier, ou remplace sa version.
    pub(crate) async fn install(self: &Arc<Self>, written: Vec<u8>) -> Result<Shown, ExtensionRefused> {
        self.put_in_place(written, None).await
    }

    /// Met un programme à la place de l'ancien. Il ne démarre que si l'accord
    /// déjà donné couvre tout ce qu'il demande. Seul le magasin peut remplacer
    /// une extension livrée.
    pub(crate) async fn put_in_place(
        self: &Arc<Self>,
        written: Vec<u8>,
        offer: Option<&Offer>,
    ) -> Result<Shown, ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let program = self.extensions.runtime()?.load(written.clone()).await?;
        let id = program.manifest().id().clone();
        let shipped = is_shipped(id.as_str());
        if shipped && offer.is_none() {
            return Err(ExtensionRefused::Reserved);
        }
        let known = {
            let all = self.extensions.all();
            match all.get(&id) {
                // Une première signature est acceptée : rien ne la contredit.
                Some(known) if known.program.author().is_some() && known.program.author() != program.author() => {
                    return Err(ExtensionRefused::OtherAuthor);
                }
                Some(known) if offer.is_some_and(|offer| !known.improved_by(offer)) => {
                    return Err(ExtensionRefused::UpToDate);
                }
                Some(known) => Some(known.standing.clone()),
                None if shipped => return Err(ExtensionRefused::Unused),
                None if all.len() >= MAX_EXTENSIONS => return Err(ExtensionRefused::TooMany),
                None => None,
            }
        };
        self.store().save_extension(&id, written).await?;
        let mut standing = known.unwrap_or_else(|| Standing {
            granted: None,
            enabled: false,
            memory: self.remember(&id, Vec::new()),
            replaced: false,
        });
        standing.replaced = shipped;
        // L'accord d'une extension livrée vient de son programme : il est écrit
        // avant que ce programme ne serve plus.
        if let Some(granted) = standing.granted.as_ref().filter(|_| shipped) {
            self.store().save_choice(&id, granted, standing.enabled).await?;
        }
        let version = program.manifest().version().to_owned();
        tracing::info!(extension = id.as_str(), "version {version} enregistrée");
        let shown = self.settle(id.clone(), program, standing).await?;
        let state = match shown.status {
            Status::ToAccept => "attend un accord",
            Status::Stopped => "est en place, arrêtée",
            Status::Outdated => "ne convient pas à cette version de Genkano",
            _ => "démarre",
        };
        tracing::info!(extension = id.as_str(), "la version {version} {state}");
        Ok(shown)
    }

    /// Accepte les permissions d'une extension, choisit ses appareils et la
    /// démarre ou l'arrête.
    pub(crate) async fn choose(self: &Arc<Self>, id: &ExtensionId, choice: Choice) -> Result<Shown, ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let (program, known) = {
            let all = self.extensions.all();
            let known = all.get(id).ok_or(ExtensionRefused::Unknown)?;
            (known.program.clone(), known.standing.clone())
        };
        let Choice { grant, enabled } = choice;
        if grant.permissions != *program.manifest().permissions() {
            return Err(ExtensionRefused::Outdated);
        }
        if enabled && self.extensions.withdrawn(&program) {
            return Err(ExtensionRefused::Withdrawn);
        }
        if enabled && grant.permissions.automation() {
            let all = self.extensions.all();
            let other = all.iter().find(|(other, known)| *other != id && known.standing.enabled && known.automates());
            if let Some((_, other)) = other {
                return Err(ExtensionRefused::Automated(other.program.manifest().name().to_owned()));
            }
        }
        self.store().save_choice(id, &grant, enabled).await?;
        self.settle(id.clone(), program, Standing { granted: Some(grant), enabled, ..known }).await
    }

    /// Relance une extension, avec le compte qu'elle a maintenant.
    pub(crate) async fn restart(self: &Arc<Self>, id: &ExtensionId) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let (program, standing) = {
            let all = self.extensions.all();
            let known = all.get(id).ok_or(ExtensionRefused::Unknown)?;
            (known.program.clone(), known.standing.clone())
        };
        self.settle(id.clone(), program, standing).await.map(drop)
    }

    /// Relance une extension sans rien de ce qu'elle gardait.
    pub(crate) async fn restart_blank(self: &Arc<Self>, id: &ExtensionId) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let (program, standing) = {
            let all = self.extensions.all();
            let known = all.get(id).ok_or(ExtensionRefused::Unknown)?;
            (known.program.clone(), known.standing.clone())
        };
        self.stop(id);
        // L'ancienne finit peut-être un dernier geste : ce qu'elle garderait encore
        // n'a plus de place où aller.
        standing.memory.send_replace(Vec::new());
        self.store().save_memory(id, Vec::new()).await?;
        let memory = self.remember(id, Vec::new());
        self.settle(id.clone(), program, Standing { memory, ..standing }).await.map(drop)
    }

    /// Retire une extension. Une extension livrée reste : seule la version du
    /// magasin s'en va, et celle de Genkano revient.
    pub(crate) async fn uninstall(self: &Arc<Self>, id: &ExtensionId) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        if is_shipped(id.as_str()) {
            let known = self.extensions.all().get(id).map(|known| known.standing.clone());
            let known = known.filter(|known| known.replaced).ok_or(ExtensionRefused::Shipped)?;
            let written = self.extensions.site.read_shipped(id.as_str()).await.map_err(|error| {
                tracing::error!(error, "extension livrée absente");
                ExtensionRefused::Missing
            })?;
            let program = self.extensions.runtime()?.load(written).await?;
            self.store().save_extension(id, Vec::new()).await?;
            let granted = Some(whole_house(&program));
            self.settle(id.clone(), program, Standing { granted, replaced: false, ..known }).await?;
            return Ok(());
        }
        if !self.extensions.all().contains_key(id) {
            return Err(ExtensionRefused::Unknown);
        }
        self.store().remove_extension(id).await?;
        self.stop(id);
        self.forget_peers(id);
        self.forget_account(id);
        self.supplied(&id.into(), false);
        self.link(id, None);
        self.extensions.cards.send_replace(());
        Ok(())
    }

    /// Arrête les programmes que le magasin a retirés. Une extension livrée
    /// revient à la version de Genkano : la maison garde ses appareils.
    pub(crate) async fn stop_withdrawn(self: &Arc<Self>) -> Result<(), ExtensionRefused> {
        let found: Vec<_> = {
            let all = self.extensions.all();
            let withdrawn = all.iter().filter(|(_, known)| self.extensions.withdrawn(&known.program));
            withdrawn.map(|(id, known)| (id.clone(), known.standing.replaced)).collect()
        };
        for (id, replaced) in found {
            if replaced {
                tracing::warn!(extension = id.as_str(), "version retirée du magasin, retour à la version livrée");
                self.uninstall(&id).await?;
                continue;
            }
            let _changing = self.extensions.changing.lock().await;
            // Une personne a pu la mettre à jour ou la retirer entre-temps.
            let known = self.extensions.all().get(&id).map(|known| (known.program.clone(), known.standing.clone()));
            let Some((program, standing)) = known else { continue };
            let Some(granted) = standing.granted.as_ref().filter(|_| standing.enabled) else { continue };
            if !self.extensions.withdrawn(&program) {
                continue;
            }
            tracing::warn!(extension = id.as_str(), "version retirée du magasin, extension arrêtée");
            self.store().save_choice(&id, granted, false).await?;
            self.settle(id, program, Standing { enabled: false, ..standing }).await?;
        }
        Ok(())
    }

    /// Démarre l'extension ESPHome avec le premier appareil : une maison sans
    /// ESPHome n'en paie rien.
    pub(crate) async fn start_esphome(self: &Arc<Self>) -> Result<(), ExtensionRefused> {
        self.start_when_needed("esphome").await
    }

    /// De quoi demander un tunnel, sauf si un administrateur a arrêté l'extension.
    pub(crate) async fn exposer(self: &Arc<Self>) -> Result<Option<Exposer>, ExtensionRefused> {
        self.start_when_needed(CLOUDFLARE).await?;
        Ok(self.extensions.exposer())
    }

    /// Démarre une extension livrée la première fois qu'elle sert.
    async fn start_when_needed(self: &Arc<Self>, name: &'static str) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        if self.extensions.all().keys().any(|known| known.as_str() == name) {
            return Ok(());
        }
        let stored = self.store().extensions().await?;
        start_shipped(self, name, &stored).await.map_err(|reason| {
            tracing::error!(extension = name, reason, "extension livrée absente");
            ExtensionRefused::Missing
        })
    }

    /// Garde la mémoire d'une extension sur le disque, jusqu'à son retrait.
    fn remember(&self, id: &ExtensionId, data: Vec<u8>) -> Memory {
        let (memory, changed) = watch::channel(data);
        tokio::spawn(save_memory(Arc::clone(self.store()), id.clone(), changed));
        Arc::new(memory)
    }

    /// Écrit tout de suite la mémoire d'une extension : un choix confirmé à une
    /// personne ne se perd pas dans une coupure.
    pub(crate) async fn keep_memory(&self, source: &Source) -> Result<(), StoreError> {
        let known = {
            let all = self.extensions.all();
            let found = all.iter().find(|(id, _)| Source::from(*id) == *source);
            found.map(|(id, installed)| (id.clone(), installed.standing.memory.borrow().clone()))
        };
        match known {
            Some((id, data)) => self.store().save_memory(&id, data).await,
            None => Ok(()),
        }
    }

    /// Arrête une extension, et l'oublie jusqu'à son prochain démarrage.
    fn stop(&self, id: &ExtensionId) {
        let stopped = self.extensions.all().remove(id);
        // Hors du verrou : l'extension peut être en train d'annoncer un
        // changement, et son arrêt attend qu'elle ait fini.
        drop(stopped);
    }

    /// Met une extension à sa place, en marche si elle peut l'être.
    async fn settle(
        self: &Arc<Self>,
        id: ExtensionId,
        program: Program,
        standing: Standing,
    ) -> Result<Shown, ExtensionRefused> {
        let Standing { granted, enabled, memory, .. } = &standing;
        let runtime = self.extensions.runtime()?;
        let source = Source::from(&id);
        let manifest = program.manifest();
        let accepted = granted.as_ref().filter(|granted| manifest.permissions().within(&granted.permissions));
        // Le choix de la personne reste écrit, pour le jour où une version convient.
        let starts = *enabled && program.is_compatible();
        let links = Kinship::of(manifest.permissions()).filter(|_| starts && accepted.is_some());
        let acquainted = match &links {
            Some(kinship) => self.acquaint(&id, kinship).await?,
            None => None,
        };
        let account = self.linked(manifest).await?;
        // L'ancienne s'arrête avant que la nouvelle démarre.
        self.stop(&id);
        let provides = |grant: &Grant| grant.permissions.provide() && program.manifest().permissions().provide();
        self.supplied(&source, starts && granted.as_ref().is_some_and(provides));
        let way = links.filter(|_| acquainted.is_some()).map(|kinship| kinship.way());
        self.link(&id, way.map(|way| (manifest.name().to_owned(), way)));
        let (peers, bluetooth) = match acquainted {
            Some(Acquainted::Local(peers)) => (Some(peers), None),
            Some(Acquainted::Bluetooth(devices)) => (None, Some(devices)),
            None => (None, None),
        };
        let mut all = self.extensions.all();
        // Un ancien programme qui finit son dernier geste garde ses propres cartes, que personne ne montre.
        let cards = Shelf::default();
        let running = granted.clone().filter(|_| starts).and_then(|grant| {
            let (orders, received) = mpsc::channel(QUEUE);
            tokio::spawn(follow_orders(Arc::downgrade(self), id.clone(), received));
            let house = Arc::new(Residence {
                hub: Arc::downgrade(self),
                orders,
                memory: Arc::downgrade(memory),
                cards: Arc::clone(&cards),
                source,
            });
            let prefix = if is_shipped(id.as_str()) { String::new() } else { format!("{}:", id.as_str()) };
            let Site { broker, matter, .. } = &self.extensions.site;
            let rules: Arc<dyn Rules> = Arc::new(Seat(Arc::downgrade(self)));
            let setup = Setup {
                grant,
                broker: broker.clone(),
                matter: matter.clone(),
                esphome: Some(self.extensions.boards.subscribe()),
                peers,
                bluetooth,
                account: account.clone(),
                rules: Some(rules),
                prefix,
            };
            Extension::spawn(runtime, program.clone(), setup, house)
        });
        let installed = Installed { program, standing, cards, account, running };
        let shown = installed.shown(self.extensions.withdrawn(&installed.program));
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
            hub.translate(extensions.translations());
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
    let boards = EsphomeBoards::clone(&hub.extensions.boards.borrow());
    let exposed = hub.store().exposed().unwrap_or_else(|error| {
        tracing::error!(%error, "domaine illisible");
        false
    });
    let used = |(name, source): &&(&str, Option<Source>)| {
        hub.extensions.site.uses(source.as_ref(), &boards) && (*name != CLOUDFLARE || exposed)
    };
    for (name, _) in SHIPPED.iter().filter(used) {
        if let Err(reason) = start_shipped(&hub, name, &stored).await {
            tracing::error!(extension = name, reason, "extension livrée absente");
        }
    }
    for id in stored.into_iter().filter(|id| !is_shipped(id)) {
        let restored = async {
            let (written, granted, enabled, data) = hub.store().extension(id.clone()).await?;
            let program = match hub.extensions.runtime()?.load(written.clone()).await {
                Err(LoadError::Incompatible(reason)) => {
                    tracing::warn!(extension = id, reason, "extension faite pour une autre version de Genkano");
                    Program::outdated(&written)?
                }
                loaded => loaded?,
            };
            let id = program.manifest().id().clone();
            let memory = hub.remember(&id, data);
            let standing = Standing { granted, enabled, memory, replaced: false };
            hub.settle(id, program, standing).await
        };
        if let Err(error) = restored.await {
            tracing::error!(extension = id, %error, "extension ignorée");
        }
    }
}

/// L'accord d'une extension livrée, donné avec Genkano.
fn whole_house(program: &Program) -> Grant {
    Grant { permissions: program.manifest().permissions().clone(), devices: Devices::All }
}

/// Démarre une extension livrée, déjà acceptée avec Genkano. Son programme
/// reste dans son dossier : seuls le choix de l'arrêter et sa mémoire sont
/// enregistrés, et la version du magasin si elle est plus récente.
async fn start_shipped(hub: &Arc<Hub>, name: &str, stored: &[String]) -> Result<(), String> {
    let written = hub.extensions.site.read_shipped(name).await?;
    let started = async {
        let known = match stored.iter().any(|known| known == name) {
            true => Some(hub.store().extension(name.to_owned()).await?),
            false => None,
        };
        let newer = known.as_ref().filter(|(other, ..)| newer(other, &written)).cloned();
        if let Some((written, granted, enabled, data)) = newer {
            match hub.extensions.runtime()?.load(written).await {
                Ok(program) => {
                    let id = program.manifest().id().clone();
                    let memory = hub.remember(&id, data);
                    let standing = Standing { granted, enabled, memory, replaced: true };
                    return hub.settle(id, program, standing).await;
                }
                // Après un retour à une version de Genkano qui ne la connaît pas.
                Err(error) => tracing::warn!(extension = name, %error, "version du magasin ignorée"),
            }
        }
        let program = hub.extensions.runtime()?.load(written).await?;
        let id = program.manifest().id().clone();
        let grant = whole_house(&program);
        let (enabled, data) = match known {
            Some((_, _, enabled, data)) => (enabled, data),
            None => {
                hub.store().save_extension(&id, Vec::new()).await?;
                hub.store().save_choice(&id, &grant, true).await?;
                (true, Vec::new())
            }
        };
        let standing = Standing { granted: Some(grant), enabled, memory: hub.remember(&id, data), replaced: false };
        hub.settle(id, program, standing).await
    };
    started.await.map(drop).map_err(|error| error.to_string())
}

/// Ce programme du magasin est une version plus récente du programme livré.
fn newer(stored: &[u8], shipped: &[u8]) -> bool {
    let read = |program| Manifest::within(program).ok();
    let (Some(stored), Some(shipped)) = (read(stored), read(shipped)) else { return false };
    let version = |manifest: &Manifest| Version::read(manifest.version());
    stored.id() == shipped.id() && version(&stored) > version(&shipped)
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

/// Écrit la mémoire d'une extension à chaque changement, sans la suivre de trop près :
/// une écriture par [`SAVE_GAP`] en moyenne, et [`SAVE_BURST`] d'avance.
async fn save_memory(store: Arc<Store>, id: ExtensionId, mut memory: watch::Receiver<Vec<u8>>) {
    let mut spare = SAVE_BURST;
    loop {
        // Le calme rend une écriture à la fois.
        let changed = match spare {
            SAVE_BURST.. => memory.changed().await,
            _ => match timeout(SAVE_GAP, memory.changed()).await {
                Ok(changed) => changed,
                Err(_) => {
                    spare += 1;
                    continue;
                }
            },
        };
        if changed.is_err() {
            return;
        }
        if spare == 0 {
            sleep(SAVE_GAP).await;
            spare = 1;
        }
        // Retirée entre-temps, l'extension ne laisse rien à celle qui la remplacerait.
        if memory.has_changed().is_err() {
            return;
        }
        spare -= 1;
        let data = memory.borrow_and_update().clone();
        if let Err(error) = store.save_memory(&id, data).await {
            tracing::error!(extension = id.as_str(), %error, "mémoire d'une extension non enregistrée");
        }
    }
}

/// La maison, vue par une extension.
struct Residence {
    hub: Weak<Hub>,
    orders: mpsc::Sender<(DeviceId, Command)>,
    /// Disparaît quand la personne oublie ce que l'extension gardait.
    memory: Weak<watch::Sender<Vec<u8>>>,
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
        let Some(hub) = self.hub.upgrade() else { return };
        let joined = matches!(&update, Update::Network(network) if hub.joins(&self.source, network));
        hub.apply(&self.source, update);
        // L'accord donné devant un téléviseur ne se redemande pas après une coupure.
        if joined {
            let source = self.source.clone();
            tokio::spawn(async move {
                if let Err(error) = hub.keep_memory(&source).await {
                    tracing::error!(%error, "mémoire d'une extension non enregistrée");
                }
            });
        }
    }

    fn saved(&self) -> Vec<u8> {
        self.memory.upgrade().map(|memory| memory.borrow().clone()).unwrap_or_default()
    }

    fn save(&self, data: Vec<u8>) {
        let Some(memory) = self.memory.upgrade() else { return };
        memory.send_if_modified(|known| {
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

    pub(crate) async fn remove_extension(self: &Arc<Self>, id: &ExtensionId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.run(move |connection| {
            let change = connection.transaction()?;
            // Ses appareils, sa clé et son compte partent avec elle.
            for table in [
                "extension WHERE id",
                "peer WHERE extension",
                "identity WHERE extension",
                "online_account WHERE extension",
            ] {
                change.execute(&format!("DELETE FROM {table} = ?1"), [&id])?;
            }
            Ok(change.commit()?)
        })
        .await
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
    use genkano_extension::SigningKey;
    use genkano_model::{Celsius, EventKind, Home, Percent, State};
    use serde_json::json;
    use tokio::time::{sleep, timeout};

    use super::*;

    type Sent = mpsc::Receiver<(DeviceId, Command)>;

    /// Une maison avec ce qu'attend l'extension d'essai.
    fn house(store: &Arc<Store>) -> (Arc<Hub>, Sent) {
        house_with(store, Site::default())
    }

    fn house_with(store: &Arc<Store>, site: Site) -> (Arc<Hub>, Sent) {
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
        (Arc::new(Hub::simulated(Arc::clone(store), home, BTreeMap::new(), commands, site).unwrap().0), sent)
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
        let memory = Arc::clone(&hub.extensions.all().get(&id).unwrap().standing.memory);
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
        assert_eq!(*hub.extensions.all().get(&id).unwrap().standing.memory.borrow(), b"souvenir");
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

    #[tokio::test]
    #[ignore = "demande la cible wasm32-wasip2"]
    async fn an_outdated_extension_waits_for_its_next_version() {
        use genkano_extension::{INTERFACE, publish};
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let guest = support::guest();
        // Faite pour une interface qui n'existe plus.
        let old = support::replaced(&guest, &format!("cards@{INTERFACE}.0"), "cards@0.10.0");
        let id = Manifest::within(&old).unwrap().id().clone();
        let grant = Grant { permissions: Manifest::within(&old).unwrap().permissions().clone(), devices: Devices::All };
        store.save_extension(&id, old.clone()).await.unwrap();
        store.save_choice(&id, &grant, true).await.unwrap();
        store.save_memory(&id, b"souvenir".to_vec()).await.unwrap();

        let (address, files) = shop().await;
        let offer = Offer::of(&guest).unwrap();
        files.lock().unwrap().insert(offer.file(), guest.clone());
        let catalog = publish(br#"{"extensions":[]}"#, vec![offer]).unwrap().0;
        files.lock().unwrap().insert("catalog.json".into(), catalog);
        let (hub, _sent) = house_with(&store, Site { store: Some(address), ..Site::default() });
        start_extensions(Arc::downgrade(&hub)).await;
        let shown = || hub.extensions.list().pop().unwrap();
        assert_eq!((shown().status, shown().enabled), (Status::Outdated, true));
        assert!(matches!(hub.install(old).await, Err(ExtensionRefused::Load(LoadError::Incompatible(_)))));

        // Une personne peut l'arrêter et la remettre en marche : elle attend toujours.
        for enabled in [false, true] {
            let choice = Choice { grant: grant.clone(), enabled };
            assert_eq!(hub.choose(&id, choice).await.unwrap().status, Status::Outdated);
        }
        // La version qui convient reprend l'accord et la mémoire, même sous le même numéro.
        hub.look_in_store().await.unwrap();
        assert_eq!(json!(hub.offered().unwrap())[0]["newer"], json!(true));
        hub.install_offer(&id).await.unwrap();
        reaches(&hub, "running").await;
        assert_eq!(json!(hub.offered().unwrap())[0]["newer"], json!(false));
        assert_eq!(*hub.extensions.all().get(&id).unwrap().standing.memory.borrow(), b"souvenir");
    }

    /// Un magasin dont les fichiers peuvent changer pendant l'essai.
    async fn shop() -> (String, Arc<Mutex<BTreeMap<String, Vec<u8>>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let files = Arc::new(Mutex::new(BTreeMap::<String, Vec<u8>>::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = Arc::clone(&files);
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut asked = [0; 4096];
                let read = stream.read(&mut asked).await.unwrap();
                let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                let name = asked.split(' ').nth(1).unwrap().trim_start_matches('/');
                let file = served.lock().unwrap().get(name).cloned();
                let (status, body) = file.map_or(("404 Not Found", Vec::new()), |body| ("200 OK", body));
                let head = format!("HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(&[head.as_bytes(), &body].concat()).await;
            }
        });
        (address, files)
    }

    #[tokio::test]
    #[ignore = "demande la cible wasm32-wasip2"]
    async fn the_store_installs_and_updates() {
        use genkano_extension::publish;
        let (address, files) = shop().await;
        let stock = |programs: &[Vec<u8>]| {
            let offers = programs.iter().map(|program| Offer::of(program).unwrap()).collect::<Vec<_>>();
            let mut files = files.lock().unwrap();
            files.extend(offers.iter().map(Offer::file).zip(programs.iter().cloned()));
            files.insert("catalog.json".into(), publish(br#"{"extensions":[]}"#, offers).unwrap().0);
        };
        let shipped = support::shipped();
        let site = || Site { shipped: shipped.clone(), store: Some(address.clone()), ..Site::default() };
        let named = |id: &str| ExtensionId::try_from(id.to_owned()).unwrap();
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let (hub, _sent) = house_with(&store, site());
        start_extensions(Arc::downgrade(&hub)).await;
        let version = |hub: &Hub, id: &str| {
            let all = hub.extensions.all();
            all.get(&named(id)).map(|installed| installed.program.manifest().version().to_owned())
        };
        let shown =
            |hub: &Hub, id: &str| hub.extensions.list().into_iter().find(|e| *e.manifest.id() == named(id)).unwrap();

        // Un magasin vide ou muet ne change rien.
        assert!(hub.offered().is_none());
        assert!(matches!(hub.look_in_store().await, Err(ExtensionRefused::NoStore)));
        assert!(matches!(hub.install_offer(&named("energy")).await, Err(ExtensionRefused::NotOffered)));

        let guest = support::guest();
        let guest_id = Manifest::within(&guest).unwrap().id().as_str().to_owned();
        let read = |name: &str| std::fs::read(shipped.join(name).with_extension("wasm")).unwrap();
        // Les vraies versions changent : celle du magasin est toujours plus récente.
        let numbered = |program: &[u8]| Manifest::within(program).unwrap().version().to_string();
        let next = |program: &[u8]| support::replaced(program, &numbered(program), "0.1.9");
        let own = numbered(&read("energy"));
        stock(&[guest.clone(), next(&read("energy")), read("history"), next(&read("zigbee"))]);
        hub.look_in_store().await.unwrap();
        let offered = json!(hub.offered().unwrap());
        let states: Vec<_> = offered.as_array().unwrap().iter().map(|o| (&o["installed"], &o["newer"])).collect();
        let (none, old) = (&json!(null), &json!(own));
        let same = &json!(numbered(&read("history")));
        let (yes, no) = (&json!(true), &json!(false));
        assert_eq!(states, [(none, no), (old, yes), (same, no), (none, no)]);

        // Une extension du magasin attend un accord, comme celle d'un fichier.
        assert_eq!(hub.install_offer(&named(&guest_id)).await.unwrap().status, Status::ToAccept);
        assert!(matches!(hub.install_offer(&named(&guest_id)).await, Err(ExtensionRefused::UpToDate)));
        assert!(matches!(hub.install_offer(&named("history")).await, Err(ExtensionRefused::UpToDate)));
        // Cette maison n'a pas de réseau Zigbee.
        assert!(matches!(hub.install_offer(&named("zigbee")).await, Err(ExtensionRefused::Unused)));

        // Une extension livrée se met à jour du magasin seulement, et garde son accord.
        assert!(matches!(hub.install(next(&read("energy"))).await, Err(ExtensionRefused::Reserved)));
        let updated = hub.install_offer(&named("energy")).await.unwrap();
        assert!(updated.replaced && updated.enabled && updated.status != Status::ToAccept);
        drop(hub);
        let (hub, _sent) = house_with(&store, site());
        start_extensions(Arc::downgrade(&hub)).await;
        assert_eq!(version(&hub, "energy").unwrap(), "0.1.9");
        assert!(shown(&hub, "energy").replaced && shown(&hub, "energy").enabled);

        // La version livrée peut revenir, et reste après un redémarrage.
        hub.uninstall(&named("energy")).await.unwrap();
        assert_eq!(version(&hub, "energy").unwrap(), own);
        assert!(matches!(hub.uninstall(&named("energy")).await, Err(ExtensionRefused::Shipped)));
        drop(hub);
        let (hub, _sent) = house_with(&store, site());
        start_extensions(Arc::downgrade(&hub)).await;
        assert_eq!(version(&hub, "energy").unwrap(), own);

        // Une version retirée s'arrête, ne redémarre pas, et une extension livrée revient à la sienne.
        let withdraw = |programs: &[&Vec<u8>]| {
            let known: Vec<_> =
                programs.iter().map(|program| json!(Offer::of(program).unwrap())["sha256"].clone()).collect();
            let written = json!({"extensions": [], "withdrawn": known}).to_string();
            files.lock().unwrap().insert("catalog.json".into(), written.into_bytes());
        };
        let accepted = |enabled| {
            let permissions = json!(Manifest::within(&guest).unwrap().permissions());
            serde_json::from_value(json!({"permissions": permissions, "devices": "all", "enabled": enabled})).unwrap()
        };
        hub.look_in_store().await.unwrap();
        hub.install_offer(&named("energy")).await.unwrap();
        hub.choose(&named(&guest_id), accepted(true)).await.unwrap();
        withdraw(&[&guest, &next(&read("energy"))]);
        hub.look_in_store().await.unwrap();
        let stopped = shown(&hub, &guest_id);
        assert!(stopped.withdrawn && !stopped.enabled && stopped.status == Status::Stopped);
        assert!(matches!(hub.choose(&named(&guest_id), accepted(true)).await, Err(ExtensionRefused::Withdrawn)));
        let back = shown(&hub, "energy");
        assert!(!back.withdrawn && !back.replaced && back.enabled);
        assert_eq!(version(&hub, "energy").unwrap(), own);
        drop(hub);
        let (hub, _sent) = house_with(&store, site());
        start_extensions(Arc::downgrade(&hub)).await;
        assert!(!shown(&hub, &guest_id).enabled);
        stock(&[guest.clone(), next(&read("energy")), read("history"), next(&read("zigbee"))]);

        // Un programme changé après la publication du catalogue est refusé.
        hub.look_in_store().await.unwrap();
        files.lock().unwrap().insert("energy-0.1.9.wasm".into(), support::replaced(&read("energy"), &own, "0.1.8"));
        assert!(matches!(hub.install_offer(&named("energy")).await, Err(ExtensionRefused::NotAsOffered)));

        // Une version du magasin illisible, après un retour en arrière, laisse celle livrée.
        let mut broken = next(&read("energy"));
        let at = broken.windows(6).position(|part| part == b"0.13.0").unwrap();
        broken[at..at + 6].copy_from_slice(b"0.10.0");
        store.save_extension(&named("energy"), broken).await.unwrap();
        drop(hub);
        let (hub, _sent) = house_with(&store, site());
        start_extensions(Arc::downgrade(&hub)).await;
        assert_eq!(version(&hub, "energy").unwrap(), own);
        assert!(!shown(&hub, "energy").replaced);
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
