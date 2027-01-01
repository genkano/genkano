use std::sync::Arc;
use std::time::Duration;

use genkano_model::{DeviceId, Event, EventKind};
use rustls::ClientConfig;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until, timeout};

use crate::esphome::Connection as EsphomeConnection;
use crate::linking::{Linker, SignIn};
use crate::live::{Call, VIEW_TIME, Viewing, WatchError};
use crate::matter::Connection as MatterConnection;
use crate::mqtt::Connection;
use crate::peers::Connection as PeersConnection;
use crate::provider::Provider;
use crate::runtime::bindings::genkano::extension::types;
use crate::runtime::{Connections, Instance, VISIT_TIME};
use crate::screens::Visit;
use crate::tunnel::{EXPOSE_TIME, Exposing};
use crate::{
    Account, Broker, CardId, Courier, EsphomeBoards, Exposure, ExposureError, Failure, Grant, House, LinkedAccount,
    MatterServer, Page, PeersSetup, Program, Route, Rules, Runtime, Settings,
};

/// Évènements gardés pour une extension lente. Au-delà, elle en perd.
const BACKLOG: usize = 256;
/// Temps entre deux recherches de commandes sans réponse.
const CLOCK: Duration = Duration::from_millis(500);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(5 * 60);
/// Après ce temps sans échec, l'attente repart de zéro.
const HEALTHY: Duration = Duration::from_secs(10 * 60);

/// L'état d'une extension, à montrer à la personne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// Elle se prépare.
    Starting,
    /// Elle reçoit les évènements.
    Running,
    /// Elle est tombée et sera relancée.
    Waiting {
        /// Pourquoi elle est tombée.
        failure: Failure,
        /// L'attente avant le prochain essai.
        delay: Duration,
    },
}

/// Ce que l'extension attend dans l'ordre.
pub(crate) enum Incoming {
    Home(Event),
    Tapped {
        card: CardId,
        button: CardId,
    },
    Visited(Visit),
    Exposing(Exposing),
    Watched(Viewing),
    SignIn(SignIn),
    SignInStopped(u64),
    /// Ce qui ne concerne qu'elle.
    Direct(types::Event),
}

/// Ce que la maison donne à une extension.
#[derive(Clone)]
pub struct Setup {
    /// L'accord d'un administrateur.
    pub grant: Grant,
    /// Le courtier MQTT, si la maison en a un.
    pub broker: Option<Broker>,
    /// Le serveur Matter, si la maison en a un.
    pub matter: Option<MatterServer>,
    /// Les appareils ESPHome de la maison, dont la liste peut changer.
    pub esphome: Option<watch::Receiver<EsphomeBoards>>,
    /// Ses appareils du réseau de la maison.
    pub peers: Option<PeersSetup>,
    /// Le compte en ligne qu'une personne a relié.
    pub account: Option<LinkedAccount>,
    /// Les automatisations, données seulement à qui peut les exécuter.
    pub rules: Option<Arc<dyn Rules>>,
    /// Le début des identifiants de ses propres appareils.
    pub prefix: String,
}

/// Une extension surveillée. Elle s'arrête quand cette valeur disparaît.
pub struct Extension {
    grant: Arc<Grant>,
    courier: Courier,
    rules: Option<Arc<dyn Rules>>,
    health: watch::Receiver<Health>,
    tls: Arc<ClientConfig>,
    task: JoinHandle<()>,
}

impl Extension {
    /// Lance une extension et la relance si elle tombe.
    ///
    /// Rend `None` si elle demande plus que ce qui a été accepté.
    pub fn spawn(runtime: Runtime, program: Program, setup: Setup, house: Arc<dyn House>) -> Option<Self> {
        let Setup { grant, broker, matter, esphome, peers, account, rules, prefix } = setup;
        let manifest = program.manifest();
        if !manifest.permissions().within(&grant.permissions) {
            return None;
        }
        // Une mise à jour qui demande moins perd le reste.
        let grant = Arc::new(Grant { permissions: manifest.permissions().clone(), devices: grant.devices });
        let label: Arc<str> = Arc::from(manifest.id().as_str());
        let provider = Arc::new(Provider::new(Arc::clone(&house), prefix));
        let broker = broker.filter(|_| !grant.permissions.mqtt().is_empty());
        let matter = matter.filter(|_| grant.permissions.matter());
        let esphome = esphome.filter(|_| grant.permissions.esphome());
        let peers = peers.filter(|_| grant.permissions.local().is_some());
        // Un jeton donné à un service ne part jamais vers un autre.
        let account = account.filter(|account| grant.permissions.account().is_some_and(|asked| account.suits(asked)));
        let rules = rules.filter(|_| grant.permissions.automation());
        let tls = runtime.tls();
        let (events, received) = mpsc::channel(BACKLOG);
        let (report, health) = watch::channel(Health::Starting);
        let courier = Courier { provider: Arc::clone(&provider), events };
        let life = Life {
            runtime,
            program,
            label,
            grant: Arc::clone(&grant),
            house,
            provider,
            broker,
            matter,
            esphome,
            peers,
            account,
            rules: rules.clone(),
            report,
        };
        Some(Self { grant, courier, rules, health, tls, task: tokio::spawn(life.run(received)) })
    }

    /// Transmet un évènement sans jamais attendre l'extension.
    pub fn notify(&self, event: &Event) {
        // Un tri avant la file : une maison bavarde ne la remplit pas pour rien.
        let wanted = match &event.kind {
            EventKind::StateChanged(state) => self.grant.may_read(&event.device, state.capability()),
            EventKind::ActionTriggered(_) => true,
            EventKind::AvailabilityChanged(_) | EventKind::CommandUpdated { .. } => false,
        };
        if wanted && self.courier.events.try_send(Incoming::Home(event.clone())).is_err() {
            tracing::debug!("évènement perdu par une extension trop lente");
        }
    }

    /// Transmet un appui sur le bouton d'une carte. Rend faux si l'extension est trop occupée.
    pub fn tap(&self, card: CardId, button: CardId) -> bool {
        self.courier.events.try_send(Incoming::Tapped { card, button }).is_ok()
    }

    /// De quoi demander ses écrans.
    pub fn visitor(&self) -> Visitor {
        Visitor(self.courier.events.clone())
    }

    /// De quoi lui demander un tunnel, si elle en a le droit.
    pub fn exposer(&self) -> Option<Exposer> {
        self.grant.permissions.tunnel().then(|| Exposer(self.courier.events.clone()))
    }

    /// De quoi lui faire relier son compte, si elle le mène elle-même.
    pub fn linker(&self) -> Option<Linker> {
        let own = self.grant.permissions.account().is_some_and(Account::is_own);
        own.then(|| Linker(self.courier.events.clone()))
    }

    /// De quoi voir ses caméras, si elle en a le droit.
    pub fn watcher(&self) -> Option<Watcher> {
        let allowed = !self.grant.permissions.live().is_empty() && self.grant.permissions.provide();
        allowed.then(|| Watcher { courier: self.courier.clone(), tls: Arc::clone(&self.tls) })
    }

    /// De quoi commander les appareils qu'elle apporte.
    pub fn courier(&self) -> Option<Courier> {
        self.grant.permissions.provide().then(|| self.courier.clone())
    }

    /// Suit l'état de l'extension.
    pub fn health(&self) -> watch::Receiver<Health> {
        self.health.clone()
    }
}

/// Demande les écrans d'une extension.
pub struct Visitor(mpsc::Sender<Incoming>);

impl Visitor {
    /// L'écran avec ces réglages, ou `None` si l'extension n'a pas répondu.
    pub async fn visit(self, screen: &CardId, settings: Settings, zone: String, now_s: i64) -> Option<Page> {
        let (reply, answer) = oneshot::channel();
        let visit = Visit { screen: screen.as_str().to_owned(), settings, zone, now_s, reply };
        self.0.try_send(Incoming::Visited(visit)).ok()?;
        timeout(VISIT_TIME, answer).await.ok()?.ok()
    }
}

/// Demande un tunnel à une extension.
pub struct Exposer(mpsc::Sender<Incoming>);

impl Exposer {
    /// Ouvre un tunnel vers la maison, et rend de quoi le tenir.
    pub async fn expose(self, exposure: Exposure) -> Result<Route, ExposureError> {
        let (reply, answer) = oneshot::channel();
        self.0.try_send(Incoming::Exposing(Exposing { exposure, reply })).map_err(|_| ExposureError::Stopped)?;
        match timeout(EXPOSE_TIME, answer).await {
            Ok(answer) => answer.unwrap_or(Err(ExposureError::Stopped)),
            Err(_) => Err(ExposureError::Unreachable),
        }
    }
}

/// Demande à une extension de montrer ses caméras.
pub struct Watcher {
    courier: Courier,
    tls: Arc<ClientConfig>,
}

impl Watcher {
    /// Ouvre la connexion où une caméra attend l'offre d'un navigateur.
    pub async fn watch(self, device: &DeviceId) -> Result<Call, WatchError> {
        let own = self.courier.provider.own(device).ok_or(WatchError::Stopped)?;
        let (reply, answer) = oneshot::channel();
        let asked = Incoming::Watched(Viewing { device: own, reply });
        self.courier.events.try_send(asked).map_err(|_| WatchError::Stopped)?;
        let meeting = match timeout(VIEW_TIME, answer).await {
            Ok(answer) => answer.unwrap_or(Err(WatchError::Stopped))?,
            Err(_) => return Err(WatchError::Unreachable),
        };
        meeting.join(self.tls).await
    }
}

impl Drop for Extension {
    fn drop(&mut self) {
        self.task.abort();
        self.courier.provider.retire();
        if let Some(rules) = &self.rules {
            rules.end();
        }
    }
}

struct Life {
    runtime: Runtime,
    program: Program,
    label: Arc<str>,
    grant: Arc<Grant>,
    house: Arc<dyn House>,
    provider: Arc<Provider>,
    broker: Option<Broker>,
    matter: Option<MatterServer>,
    esphome: Option<watch::Receiver<EsphomeBoards>>,
    peers: Option<PeersSetup>,
    account: Option<LinkedAccount>,
    rules: Option<Arc<dyn Rules>>,
    report: watch::Sender<Health>,
}

impl Life {
    async fn run(self, mut events: mpsc::Receiver<Incoming>) {
        let mut delay = FIRST_RETRY;
        loop {
            self.report.send_replace(Health::Starting);
            if self.grant.permissions.provide() {
                self.provider.begin();
            }
            let since = Instant::now();
            let Err(failure) = self.live(&mut events).await else { return };
            // Ses cartes ne sont plus à jour, et leurs boutons ne font plus rien.
            self.house.show(Vec::new());
            if self.grant.permissions.provide() {
                self.provider.fall();
            }
            if let Some(rules) = &self.rules {
                rules.end();
            }
            if since.elapsed() >= HEALTHY {
                delay = FIRST_RETRY;
            }
            tracing::warn!(extension = %self.label, %failure, ?delay, "extension arrêtée, nouvel essai plus tard");
            self.report.send_replace(Health::Waiting { failure, delay });
            sleep(delay).await;
            delay = (delay * 2).min(LONGEST_RETRY);
            // Elle relira la maison en démarrant : ces évènements sont périmés.
            while events.try_recv().is_ok() {}
        }
    }

    /// Fait vivre l'extension jusqu'à son échec, ou jusqu'à la fin de la maison.
    async fn live(&self, events: &mut mpsc::Receiver<Incoming>) -> Result<(), Failure> {
        let (label, grant, house) = (Arc::clone(&self.label), Arc::clone(&self.grant), Arc::clone(&self.house));
        let name = format!("genkano-{label}");
        // Sans connexion, l'expéditeur disparaît et rien n'est attendu.
        let (sender, mut messages) = mpsc::channel(BACKLOG);
        let broker =
            self.broker.clone().map(|broker| Connection::open(broker, name, Arc::clone(&label), sender.clone()));
        let matter =
            self.matter.clone().map(|server| MatterConnection::open(server, Arc::clone(&label), sender.clone()));
        let esphome = self.esphome.clone().map(|boards| EsphomeConnection::open(boards, sender));
        let peers = self.peers.clone().map(PeersConnection::new);
        let connections =
            Connections { broker, matter, esphome, peers, account: self.account.clone(), rules: self.rules.clone() };
        let provider = Arc::clone(&self.provider);
        let mut instance: Instance =
            self.runtime.launch(&self.program, label, grant, house, provider, connections).await?;
        if let Some(rules) = &self.rules {
            rules.begin();
        }
        self.report.send_replace(Health::Running);
        let mut clock = interval(CLOCK);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let wake = instance.wake();
            tokio::select! {
                event = events.recv() => match event {
                    Some(Incoming::Home(event)) => instance.event(event).await?,
                    Some(Incoming::Tapped { card, button }) => instance.tapped(card, button).await?,
                    Some(Incoming::Visited(visit)) => instance.visited(visit).await?,
                    Some(Incoming::Exposing(exposing)) => instance.exposing(exposing).await?,
                    Some(Incoming::Watched(viewing)) => instance.watched(viewing).await?,
                    Some(Incoming::SignIn(asked)) => instance.signing_in(asked).await?,
                    Some(Incoming::SignInStopped(id)) => instance.sign_in_stopped(id).await?,
                    Some(Incoming::Direct(event)) => instance.direct(event).await?,
                    None => return Ok(()),
                },
                Some(news) = news(self.rules.as_deref()) => instance.news(news).await?,
                Some(event) = messages.recv() => instance.direct(event).await?,
                _ = clock.tick(), if self.provider.is_waiting() => self.provider.tick(),
                Some(event) = instance.heard() => instance.direct(event).await?,
                () = sleep_until(wake.unwrap_or_else(Instant::now)), if wake.is_some() => instance.timer().await?,
            }
        }
    }
}

/// La prochaine nouvelle, ou rien si l'extension n'exécute pas les automatisations.
async fn news(rules: Option<&dyn Rules>) -> Option<String> {
    Some(rules?.news().await)
}
