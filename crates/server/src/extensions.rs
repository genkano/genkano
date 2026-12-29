//! Les extensions installées : leur sauvegarde, l'accord donné et leur vie.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use rusty_home_extension::{
    Extension, ExtensionId, Failure, Grant, Health, House, LoadError, Manifest, Permissions, Program, Refusal, Runtime,
    SeenDevice, SeenRoom,
};
use rusty_home_model::{Command, Device, DeviceId, DeviceStates, Event};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

use crate::Hub;
use crate::hub::World;
use crate::store::{Store, StoreError};

const MAX_EXTENSIONS: usize = 30;
/// Commandes d'une extension en attente d'envoi. Au-delà, elle est refusée.
const QUEUE: usize = 32;
/// Temps entre deux écritures de la mémoire d'une extension, pour ménager la carte SD.
const SAVE_GAP: Duration = Duration::from_secs(10);

/// Ce qu'une extension garde d'un démarrage à l'autre.
type Memory = Arc<watch::Sender<Vec<u8>>>;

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
    #[error("Cette extension demande d'autres permissions que celles acceptées. Relis-les.")]
    Outdated,
    #[error("Il y a déjà {MAX_EXTENSIONS} extensions. Retires-en une d'abord.")]
    TooMany,
    #[error("Installation refusée : {0}.")]
    Load(#[from] LoadError),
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
    /// L'accord donné, peut-être à une version plus ancienne.
    granted: Option<Grant>,
    enabled: bool,
    #[serde(flatten)]
    status: Status,
}

struct Installed {
    program: Program,
    granted: Option<Grant>,
    enabled: bool,
    memory: Memory,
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
            granted: self.granted.clone(),
            enabled: self.enabled,
            status,
        }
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
}

impl Extensions {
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

    fn runtime(&self) -> Result<Runtime, LoadError> {
        let mut runtime = self.runtime.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(runtime) = &*runtime {
            return Ok(runtime.clone());
        }
        Ok(runtime.insert(Runtime::new()?).clone())
    }

    fn all(&self) -> MutexGuard<'_, BTreeMap<ExtensionId, Installed>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Hub {
    /// Installe une extension, ou remplace sa version. Elle ne démarre que si
    /// l'accord déjà donné couvre tout ce qu'elle demande.
    pub(crate) async fn install(self: &Arc<Self>, written: Vec<u8>) -> Result<Shown, ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        let program = self.extensions.runtime()?.load(written.clone()).await?;
        let id = program.manifest().id().clone();
        let known = {
            let all = self.extensions.all();
            match all.get(&id) {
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
        self.store().save_choice(id, &grant, enabled).await?;
        self.settle(id.clone(), program, Some(grant), enabled, memory).map_err(Into::into)
    }

    pub(crate) async fn uninstall(&self, id: &ExtensionId) -> Result<(), ExtensionRefused> {
        let _changing = self.extensions.changing.lock().await;
        if !self.extensions.all().contains_key(id) {
            return Err(ExtensionRefused::Unknown);
        }
        self.store().remove_extension(id).await?;
        self.extensions.all().remove(id);
        Ok(())
    }

    /// Garde la mémoire d'une extension sur le disque, jusqu'à son retrait.
    fn remember(&self, id: &ExtensionId, data: Vec<u8>) -> Memory {
        let (memory, changed) = watch::channel(data);
        tokio::spawn(save_memory(Arc::clone(self.store()), id.clone(), changed));
        Arc::new(memory)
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
        let mut all = self.extensions.all();
        // L'ancienne s'arrête avant que la nouvelle démarre.
        all.remove(&id);
        let running = granted.clone().filter(|_| enabled).and_then(|grant| {
            let (orders, received) = mpsc::channel(QUEUE);
            tokio::spawn(follow_orders(Arc::downgrade(self), id.clone(), received));
            let house = Arc::new(Residence { hub: Arc::downgrade(self), orders, memory: Arc::clone(&memory) });
            Extension::spawn(runtime, program.clone(), grant, house)
        });
        let installed = Installed { program, granted, enabled, memory, running };
        let shown = installed.shown();
        all.insert(id, installed);
        Ok(shown)
    }
}

/// Reprend les extensions installées. Une seule illisible n'arrête pas les autres.
pub(crate) async fn start_extensions(hub: Weak<Hub>) {
    let Some(hub) = hub.upgrade() else { return };
    // Personne n'installe pendant ce temps : la liste serait incomplète.
    let _changing = hub.extensions.changing.lock().await;
    let stored = match hub.store().extensions().await {
        Ok(stored) => stored,
        Err(error) => return tracing::error!(%error, "extensions illisibles, aucune ne démarre"),
    };
    for id in stored {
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

    use rusty_home_model::{Capability, Celsius, EventKind, Home, State};
    use serde_json::json;
    use tokio::time::{sleep, timeout};

    use super::*;

    type Sent = mpsc::Receiver<(DeviceId, Command)>;

    /// Une maison avec ce qu'attend l'extension d'essai.
    fn house(store: &Arc<Store>) -> (Arc<Hub>, Sent) {
        let mut home = Home::default();
        for (id, capability) in [("lamp", Capability::Power), ("sensor", Capability::Temperature)] {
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
        (Arc::new(Hub::simulated(Arc::clone(store), home, BTreeMap::new(), commands).unwrap().0), sent)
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
        hub.apply(rusty_home_zigbee::Update::Event(event));
        let order = timeout(Duration::from_secs(5), sent.recv()).await.unwrap().unwrap();
        assert_eq!(order, (DeviceId::new("lamp").unwrap(), Command::SetPower(true)));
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

        // Une mise à jour garde l'accord, sauf si elle demande autre chose.
        hub.install(support::replaced(&guest, "0.1.0", "0.1.1")).await.unwrap();
        reaches(&hub, "running").await;
        assert_eq!(kept().await, b"souvenir");
        assert_eq!(*hub.extensions.all().get(&id).unwrap().memory.borrow(), b"souvenir");
        let curious = support::replaced(&guest, r#""temperature""#, r#""illuminance""#);
        assert_eq!(hub.install(curious).await.unwrap().status, Status::ToAccept);
        hub.install(guest).await.unwrap();
        reaches(&hub, "running").await;

        assert_eq!(hub.choose(&id, choice(asked, false)).await.unwrap().status, Status::Stopped);
        hub.uninstall(&id).await.unwrap();
        assert!(hub.extensions.list().is_empty());
        assert!(matches!(hub.uninstall(&id).await, Err(ExtensionRefused::Unknown)));
        assert!(store.extensions().await.unwrap().is_empty());
    }
}
