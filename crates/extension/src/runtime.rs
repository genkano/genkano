use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use rusty_home_model::{Capability, Command, DeviceId, DeviceStates, Event, EventKind};
use thiserror::Error;
use tokio::time::{Instant, sleep, timeout};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::Grant;
use bindings::rusty_home::extension::{home, host, types};

pub(crate) mod bindings {
    #![allow(missing_docs)]
    wasmtime::component::bindgen!({ path: "wit", exports: { default: async } });
}

/// Un programme plus gros est refusé avant d'être compilé.
const MAX_PROGRAM: usize = 16 * 1024 * 1024;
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
/// Une extension qui calcule laisse la place aux autres à chaque battement.
const BEAT: Duration = Duration::from_millis(10);
const MAX_LINE: usize = 500;
/// Lignes de journal et commandes permises en une minute.
const MAX_LINES: u32 = 60;
const MAX_COMMANDS: u32 = 60;
const MINUTE: Duration = Duration::from_secs(60);

/// Un appareil tel que la maison le montre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDevice {
    /// L'identifiant de l'appareil.
    pub id: DeviceId,
    /// Son nom.
    pub name: String,
    /// Le nom de sa pièce, s'il est sur le plan.
    pub room: Option<String>,
    /// Tout ce qu'il sait faire. L'extension n'en voit que la part permise.
    pub capabilities: Vec<Capability>,
}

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
/// Aucune de ces fonctions ne doit attendre.
pub trait House: Send + Sync + 'static {
    /// Tous les appareils.
    fn devices(&self) -> Vec<SeenDevice>;
    /// Un appareil et ses dernières valeurs.
    fn device(&self, id: &DeviceId) -> Option<(SeenDevice, DeviceStates)>;
    /// Met une commande dans la file de la maison.
    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal>;
}

/// L'extension ne peut pas être chargée.
#[derive(Debug, Error)]
pub enum LoadError {
    /// Le fichier est trop gros.
    #[error("le programme dépasse {} Mo", MAX_PROGRAM / 1024 / 1024)]
    TooBig,
    /// Le fichier n'est pas une extension pour cette version de Rusty Home.
    #[error("ce programme n'est pas une extension compatible : {0}")]
    Incompatible(String),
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
    engine: Engine,
    linker: Arc<Linker<Guest>>,
    pulse: Arc<Pulse>,
}

/// Une extension compilée, prête à être lancée.
#[derive(Clone)]
pub struct Program(bindings::ExtensionPre<Guest>);

impl Runtime {
    /// Prépare le moteur et le fil qui rythme les extensions.
    pub fn new() -> Result<Self, LoadError> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(incompatible)?;
        let mut linker = Linker::new(&engine);
        // Les bibliothèques standard en ont besoin. Le contexte donné reste vide.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(incompatible)?;
        bindings::Extension::add_to_linker::<_, HasSelf<_>>(&mut linker, |guest| guest).map_err(incompatible)?;
        let pulse = Pulse::start(engine.clone());
        Ok(Self { engine, linker: Arc::new(linker), pulse })
    }

    /// Vérifie et compile une extension. Le travail peut prendre plusieurs
    /// secondes sur une petite machine : il se fait à côté du serveur.
    pub async fn load(&self, program: Vec<u8>) -> Result<Program, LoadError> {
        if program.len() > MAX_PROGRAM {
            return Err(LoadError::TooBig);
        }
        let Self { engine, linker, .. } = self.clone();
        let compiled = tokio::task::spawn_blocking(move || {
            let component = Component::from_binary(&engine, &program)?;
            bindings::ExtensionPre::new(linker.instantiate_pre(&component)?)
        });
        let compiled = compiled.await.map_err(|error| LoadError::Incompatible(error.to_string()))?;
        compiled.map(Program).map_err(incompatible)
    }

    /// Lance une extension et la laisse se préparer.
    pub(crate) async fn launch(
        &self,
        Program(program): &Program,
        label: Arc<str>,
        grant: Arc<Grant>,
        house: Arc<dyn House>,
    ) -> Result<Instance, Failure> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY)
            .memories(MAX_MEMORIES)
            .table_elements(MAX_TABLE)
            .tables(MAX_PARTS)
            .instances(MAX_PARTS)
            .build();
        let mut table = ResourceTable::new();
        table.set_max_capacity(MAX_RESOURCES);
        let guest = Guest {
            label,
            grant,
            house,
            limits,
            wasi: WasiCtx::builder().allow_tcp(false).allow_udp(false).build(),
            table,
            lines: Budget::new(MAX_LINES),
            commands: Budget::new(MAX_COMMANDS),
            wake: None,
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
            let extension = program.instantiate_async(&mut store).await?;
            let started = extension.call_start(&mut store).await?;
            Ok((extension, started))
        });
        let (extension, started) = finished(ready.await)?;
        started.map_err(|reason| Failure::NotStarted(shortened(&reason)))?;
        Ok(Instance { extension, store, pulse: Arc::clone(&self.pulse) })
    }
}

fn incompatible(error: wasmtime::Error) -> LoadError {
    LoadError::Incompatible(shortened(&format!("{error:#}")))
}

fn finished<T>(result: Result<wasmtime::Result<T>, tokio::time::error::Elapsed>) -> Result<T, Failure> {
    match result {
        Err(_) => Err(Failure::TooSlow),
        Ok(Err(error)) => Err(Failure::Crashed(shortened(&error.root_cause().to_string()))),
        Ok(Ok(value)) => Ok(value),
    }
}

/// Une extension en marche. Après un échec, elle ne doit plus servir.
pub(crate) struct Instance {
    extension: bindings::Extension,
    store: Store<Guest>,
    pulse: Arc<Pulse>,
}

impl Instance {
    /// Le réveil demandé par l'extension.
    pub(crate) fn wake(&self) -> Option<Instant> {
        self.store.data().wake
    }

    pub(crate) async fn timer(&mut self) -> Result<(), Failure> {
        self.store.data_mut().wake = None;
        self.handle(types::Event::Timer).await
    }

    /// Transmet un évènement, si l'extension a le droit de le connaître.
    pub(crate) async fn event(&mut self, event: Event) -> Result<(), Failure> {
        match visible(&self.store.data().grant, &*self.store.data().house, event) {
            Some(event) => self.handle(event).await,
            None => Ok(()),
        }
    }

    async fn handle(&mut self, event: types::Event) -> Result<(), Failure> {
        let _beating = self.pulse.beat();
        finished(timeout(EVENT_TIME, self.extension.call_handle(&mut self.store, &event)).await)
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
    (!capabilities.is_empty()).then(|| types::Device { id: id.into(), name, room, capabilities })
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
