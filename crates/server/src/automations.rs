//! Les automatisations, côté maison : leur sauvegarde, ce que l'extension qui
//! les exécute doit savoir, et l'envoi de leurs commandes.

use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::OptionalExtension;
use rusty_home_automation::{
    Automation, AutomationId, News, Origin, Pending, Place, Scene, SceneCommand, SceneId, Trace, Trial, Unplayable,
    Wish,
};
use rusty_home_extension::{Rules, Unreadable};
use rusty_home_model::{Command, DeviceId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::{sleep, timeout};

use crate::Hub;
use crate::hub::World;
use crate::store::{Store, StoreError};

/// Commandes en attente d'envoi. Au-delà, les suivantes sont perdues : la
/// maison ne s'arrête jamais pour attendre une automatisation.
const QUEUE: usize = 1024;
/// Nouvelles en attente. Au-delà, l'extension reçoit de nouveau toute la maison.
const BACKLOG: usize = 4096;
/// Le temps de répondre à une personne, même si l'extension démarre.
const ANSWER_TIME: Duration = Duration::from_secs(10);
/// Temps entre deux écritures des attentes, pour ménager la carte SD.
const SAVE_GAP: Duration = Duration::from_secs(1);

/// Les attentes de chaque automatisation.
type AllPending = BTreeMap<AutomationId, Pending>;

/// Une commande demandée par une automatisation.
struct Order {
    origin: Origin,
    automation: AutomationId,
    device: DeviceId,
    command: Command,
}

/// Ce que l'extension répond à une personne.
enum Answer {
    Traces(Vec<Trace>),
    Trial(Result<Trace, Unplayable>),
}

/// Ce que l'extension doit encore apprendre. Rangé avec la maison : son ordre
/// est celui des changements.
#[derive(Default)]
pub(crate) struct Feed {
    /// Une extension écoute.
    active: bool,
    /// Elle doit d'abord recevoir toute la maison.
    whole: bool,
    queue: VecDeque<News>,
    asks: BTreeMap<u64, oneshot::Sender<Answer>>,
}

impl Feed {
    fn push(&mut self, news: News) {
        let question = matches!(news, News::Traces { .. } | News::Trial { .. });
        // Une question attend que l'extension soit prête.
        if !question && (!self.active || self.whole) {
            return;
        }
        if self.queue.len() >= BACKLOG {
            tracing::warn!("nouvelles perdues pour les automatisations, la maison leur est racontée de nouveau");
            self.restart();
        }
        self.queue.push_back(news);
    }

    /// Remplace les nouvelles par toute la maison. Les questions restent.
    fn restart(&mut self) {
        self.whole = true;
        let Self { queue, asks, .. } = self;
        queue.retain(
            |news| matches!(news, News::Traces { ask, .. } | News::Trial { ask, .. } if asks.contains_key(ask)),
        );
    }
}

/// De quoi parler à l'extension, et envoyer ses commandes.
pub(crate) struct Automations {
    orders: mpsc::Sender<Order>,
    pending: watch::Sender<AllPending>,
    told: Arc<Notify>,
    next_ask: AtomicU64,
}

/// L'autre côté, suivi par [`follow_automations`].
pub(crate) struct Orders {
    orders: mpsc::Receiver<Order>,
    pending: watch::Receiver<AllPending>,
}

impl Automations {
    pub(crate) fn new() -> (Self, Orders) {
        let (orders, received) = mpsc::channel(QUEUE);
        let (pending, changed) = watch::channel(AllPending::new());
        let told = Arc::default();
        (Self { orders, pending, told, next_ask: AtomicU64::new(1) }, Orders { orders: received, pending: changed })
    }

    /// Raconte un changement que `world` contient déjà.
    pub(crate) fn tell(&self, world: &mut World, news: News) {
        world.feed.push(news);
        self.told.notify_one();
    }
}

/// Envoie les commandes, jusqu'à la fin de la maison.
pub(crate) async fn follow_automations(hub: Weak<Hub>, Orders { mut orders, pending }: Orders) {
    if let Some(hub) = hub.upgrade() {
        tokio::spawn(save_pending(Arc::clone(hub.store()), pending));
    }
    while let Some(Order { origin, automation, device, command }) = orders.recv().await {
        let Some(hub) = hub.upgrade() else { return };
        if let Err(reason) = hub.command(device.clone(), command, Some((automation, origin))).await {
            tracing::warn!(automation = automation.0, reason, "commande d'une automatisation refusée");
            hub.automations.tell(&mut hub.world(), News::Failed { automation, origin, device, reason });
        }
    }
}

/// Le fuseau horaire de cette machine, sous une forme que l'extension peut relire.
pub(crate) fn system_zone() -> String {
    let zone = TimeZone::system();
    if let Some(name) = zone.iana_name() {
        return name.to_owned();
    }
    // Une copie de fuseau sans nom : un fuseau connu qui change aux mêmes moments la remplace.
    let now = Timestamp::now();
    let alike = |known: &TimeZone| {
        let changes = |zone: &TimeZone| {
            zone.following(now).take(4).map(|one| (one.timestamp(), one.offset())).collect::<Vec<_>>()
        };
        known.to_offset(now) == zone.to_offset(now) && changes(known) == changes(&zone)
    };
    let known = jiff::tz::db().available().map(|name| name.to_string());
    let found = known.into_iter().find(|name| TimeZone::get(name).is_ok_and(|zone| alike(&zone)));
    found.unwrap_or_else(|| {
        tracing::warn!("fuseau horaire de la machine inconnu, l'heure universelle le remplace");
        "UTC".into()
    })
}

/// La place de l'extension qui exécute les automatisations.
pub(crate) struct Seat(pub(crate) Weak<Hub>);

impl Rules for Seat {
    fn begin(&self) {
        let Some(hub) = self.0.upgrade() else { return };
        let mut world = hub.world();
        world.feed.active = true;
        world.feed.restart();
        // Les prochaines traces repartent de zéro.
        world.asked.clear();
        hub.automations.told.notify_one();
    }

    fn news(&self) -> Pin<Box<dyn Future<Output = String> + Send>> {
        let hub = self.0.clone();
        Box::pin(async move {
            loop {
                let told = match hub.upgrade() {
                    // La maison s'arrête, et l'extension avec elle.
                    None => return std::future::pending().await,
                    Some(hub) => match hub.next_news() {
                        Some(news) => return news,
                        None => Arc::clone(&hub.automations.told),
                    },
                };
                told.notified().await;
            }
        })
    }

    fn heard(&self, message: String) -> Result<(), Unreadable> {
        let wish = serde_json::from_str(&message).map_err(|error| {
            tracing::warn!(%error, "demande illisible des automatisations");
            Unreadable
        })?;
        if let Some(hub) = self.0.upgrade() {
            hub.grant(wish);
        }
        Ok(())
    }

    fn end(&self) {
        if let Some(hub) = self.0.upgrade() {
            // Les questions sans réponse échouent tout de suite.
            hub.world().feed = Feed::default();
        }
    }
}

/// Écrit les attentes à chaque changement, jusqu'à la fin de la maison.
async fn save_pending(store: Arc<Store>, mut pending: watch::Receiver<AllPending>) {
    while pending.changed().await.is_ok() {
        let current = pending.borrow_and_update().clone();
        if let Err(error) = store.save_pending(current).await {
            tracing::error!(%error, "attentes des automatisations non enregistrées");
        }
        sleep(SAVE_GAP).await;
    }
}

/// Une liste enregistrée, avec un numéro par élément.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Shelf {
    Automations,
    Scenes,
}

impl Shelf {
    fn table(self) -> &'static str {
        match self {
            Self::Automations => "automation",
            Self::Scenes => "scene",
        }
    }
}

impl Store {
    /// Les éléments enregistrés. Un seul illisible n'empêche pas la maison de
    /// démarrer : il reste dans le fichier, sans servir.
    pub(crate) fn shelf<T: DeserializeOwned>(&self, shelf: Shelf) -> Result<Vec<(i64, T)>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(&format!("SELECT id, definition FROM {}", shelf.table()))?;
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut items = Vec::new();
        for row in rows {
            let (id, definition): (i64, String) = row?;
            match serde_json::from_str(&definition) {
                Ok(item) => items.push((id, item)),
                Err(error) => tracing::error!(?shelf, id, %error, "élément enregistré illisible, ignoré"),
            }
        }
        Ok(items)
    }

    pub(crate) async fn add(self: &Arc<Self>, shelf: Shelf, item: &impl Serialize) -> Result<i64, StoreError> {
        let definition = serde_json::to_string(item)?;
        self.run(move |connection| {
            connection.execute(&format!("INSERT INTO {} (definition) VALUES (?1)", shelf.table()), [definition])?;
            Ok(connection.last_insert_rowid())
        })
        .await
    }

    /// Remplace un élément, ou rend `false` s'il n'existe pas.
    pub(crate) async fn change(
        self: &Arc<Self>,
        shelf: Shelf,
        id: i64,
        item: &impl Serialize,
    ) -> Result<bool, StoreError> {
        let definition = serde_json::to_string(item)?;
        self.run(move |connection| {
            let change = connection.transaction()?;
            let query = format!("UPDATE {} SET definition = ?2 WHERE id = ?1", shelf.table());
            let known = change.execute(&query, (id, definition))? > 0;
            if let Shelf::Automations = shelf {
                // Une attente n'a de sens qu'avec sa définition.
                change.execute("DELETE FROM pending WHERE automation = ?1", [id])?;
            }
            change.commit()?;
            Ok(known)
        })
        .await
    }

    /// Efface un élément, ou rend `false` s'il n'existe pas.
    pub(crate) async fn remove(self: &Arc<Self>, shelf: Shelf, id: i64) -> Result<bool, StoreError> {
        self.run(move |connection| {
            Ok(connection.execute(&format!("DELETE FROM {} WHERE id = ?1", shelf.table()), [id])? > 0)
        })
        .await
    }

    /// Les attentes au moment de l'arrêt. Une seule illisible est oubliée.
    pub(crate) fn pending(&self) -> Result<AllPending, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare("SELECT automation, data FROM pending")?;
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let rows: Vec<(i64, String)> = rows.collect::<Result<_, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, data)| Some((AutomationId(id), serde_json::from_str(&data).ok()?)))
            .collect())
    }

    async fn save_pending(self: &Arc<Self>, pending: AllPending) -> Result<(), StoreError> {
        self.run(move |connection| {
            let change = connection.transaction()?;
            change.execute("DELETE FROM pending", [])?;
            for (id, pending) in pending {
                // L'automatisation a pu être effacée entre-temps.
                change.execute(
                    "INSERT INTO pending (automation, data) SELECT id, ?2 FROM automation WHERE id = ?1",
                    (id.0, serde_json::to_string(&pending)?),
                )?;
            }
            Ok(change.commit()?)
        })
        .await
    }

    /// L'endroit de la maison, s'il est réglé.
    pub(crate) fn place(&self) -> Result<Option<Place>, StoreError> {
        let connection = self.connection();
        let data: Option<String> = connection.query_row("SELECT data FROM place", [], |row| row.get(0)).optional()?;
        // Un endroit illisible n'empêche que les horaires du soleil.
        Ok(data.and_then(|data| {
            serde_json::from_str(&data).inspect_err(|error| tracing::error!(%error, "endroit illisible, ignoré")).ok()
        }))
    }

    pub(crate) async fn save_place(self: &Arc<Self>, place: &Place) -> Result<(), StoreError> {
        let data = serde_json::to_string(place)?;
        self.run(move |connection| {
            connection.execute("INSERT OR REPLACE INTO place (id, data) VALUES (1, ?1)", [data])?;
            Ok(())
        })
        .await
    }

    /// Quelqu'un est à la maison, ou `None` sans aucun compte.
    pub(crate) fn occupied(&self) -> Result<Option<bool>, StoreError> {
        let home: Option<i64> = self.connection().query_row("SELECT MAX(home) FROM account", [], |row| row.get(0))?;
        Ok(home.map(|home| home > 0))
    }
}

/// Ce que l'interface a demandé n'est pas possible.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ChangeRefused {
    #[error("Cet élément n'existe plus.")]
    Unknown,
    #[error("Une scène de cette automatisation n'existe plus.")]
    UnknownScene,
    #[error("L'automatisation « {0} » utilise cette scène.")]
    SceneUsed(String),
    #[error("Les automatisations sont arrêtées. Remets leur extension en marche.")]
    Stopped,
    #[error("Les automatisations n'ont pas répondu. Réessaie dans un instant.")]
    Silent,
    #[error(transparent)]
    Unplayable(#[from] Unplayable),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

impl Hub {
    /// Enregistre une automatisation et la met en marche. Sans numéro, elle est nouvelle.
    pub(crate) async fn save_automation(&self, id: Option<i64>, automation: Automation) -> Result<i64, ChangeRefused> {
        let _saving = self.saving.lock().await;
        if automation.scenes().iter().any(|scene| !self.world().scenes.contains_key(scene)) {
            return Err(ChangeRefused::UnknownScene);
        }
        let id = self.save(Shelf::Automations, id, &automation).await?;
        let mut world = self.world();
        let id = AutomationId(id);
        // Une attente n'a de sens qu'avec sa définition.
        if world.automations.insert(id, automation.clone()).is_some_and(|known| known != automation) {
            world.pending.remove(&id);
        } else if world.pending.contains_key(&id) {
            // La même définition continue : son attente vient d'être effacée du disque.
            self.automations.pending.send_replace(world.pending.clone());
        }
        self.automations.tell(&mut world, News::Automation { id, automation: Some(Box::new(automation)) });
        Ok(id.0)
    }

    /// Arrête et efface une automatisation.
    pub(crate) async fn remove_automation(&self, id: i64) -> Result<(), ChangeRefused> {
        let _saving = self.saving.lock().await;
        let known = self.store().remove(Shelf::Automations, id).await?;
        let (mut world, id) = (self.world(), AutomationId(id));
        world.automations.remove(&id);
        world.pending.remove(&id);
        self.automations.tell(&mut world, News::Automation { id, automation: None });
        if known { Ok(()) } else { Err(ChangeRefused::Unknown) }
    }

    /// Lit les automatisations, triées par numéro.
    pub(crate) fn automations<T>(&self, read: impl Fn(i64, &Automation) -> T) -> Vec<T> {
        self.world().automations.iter().map(|(id, automation)| read(id.0, automation)).collect()
    }

    /// Demande quelque chose à l'extension qui exécute les automatisations.
    async fn ask(&self, news: impl FnOnce(u64) -> News) -> Result<Answer, ChangeRefused> {
        if !self.extensions.automates() {
            return Err(ChangeRefused::Stopped);
        }
        let ask = self.automations.next_ask.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = oneshot::channel();
        {
            let mut world = self.world();
            world.feed.asks.insert(ask, reply);
            self.automations.tell(&mut world, news(ask));
        }
        let answer = timeout(ANSWER_TIME, answer).await;
        self.world().feed.asks.remove(&ask);
        answer.ok().and_then(Result::ok).ok_or(ChangeRefused::Silent)
    }

    /// Lit les dernières traces d'une automatisation, la plus récente d'abord.
    pub(crate) async fn traces(&self, id: i64) -> Result<Vec<Trace>, ChangeRefused> {
        let id = AutomationId(id);
        if !self.world().automations.contains_key(&id) {
            return Err(ChangeRefused::Unknown);
        }
        match self.ask(|ask| News::Traces { ask, id }).await? {
            Answer::Traces(traces) => Ok(traces),
            Answer::Trial(_) => Err(ChangeRefused::Silent),
        }
    }

    /// Joue une automatisation sur une copie de la maison, sans rien envoyer.
    pub(crate) async fn play(&self, trial: Trial) -> Result<Trace, ChangeRefused> {
        match self.ask(|ask| News::Trial { ask, trial: Box::new(trial) }).await? {
            Answer::Trial(played) => Ok(played?),
            Answer::Traces(_) => Err(ChangeRefused::Silent),
        }
    }

    /// La prochaine nouvelle de l'extension, écrite hors du verrou de la maison.
    fn next_news(&self) -> Option<String> {
        let news = {
            let mut world = self.world();
            if !world.feed.active {
                return None;
            }
            if std::mem::take(&mut world.feed.whole) {
                News::Home(Box::new(world.surroundings()))
            } else {
                world.feed.queue.pop_front()?
            }
        };
        let written = serde_json::to_string(&news);
        written.inspect_err(|error| tracing::error!(%error, "nouvelle impossible à écrire")).ok()
    }

    /// Fait ce que l'extension demande.
    fn grant(&self, wish: Wish) {
        let answer = |ask, answer| {
            if let Some(reply) = self.world().feed.asks.remove(&ask) {
                let _ = reply.send(answer);
            }
        };
        match wish {
            Wish::Command { automation, origin, device, command } => {
                if self.automations.orders.try_send(Order { origin, automation, device, command }).is_err() {
                    tracing::error!(automation = automation.0, "commande perdue, trop d'autres attendent");
                }
            }
            Wish::Pending(mut pending) => {
                let mut world = self.world();
                pending.retain(|id, _| world.automations.contains_key(id));
                // Une écriture inutile retarderait la suivante.
                if world.pending != pending {
                    world.pending.clone_from(&pending);
                    self.automations.pending.send_replace(pending);
                }
            }
            Wish::Traces { ask, traces } => answer(ask, Answer::Traces(traces)),
            Wish::Played { ask, trace } => answer(ask, Answer::Trial(Ok(trace))),
            Wish::Unplayable { ask, reason } => answer(ask, Answer::Trial(Err(reason))),
        }
    }

    /// Enregistre une scène. Sans numéro, elle est nouvelle.
    pub(crate) async fn save_scene(&self, id: Option<i64>, scene: Scene) -> Result<i64, ChangeRefused> {
        let _saving = self.saving.lock().await;
        let id = self.save(Shelf::Scenes, id, &scene).await?;
        let mut world = self.world();
        world.scenes.insert(SceneId(id), scene.clone());
        self.automations.tell(&mut world, News::Scene { id: SceneId(id), scene: Some(scene) });
        Ok(id)
    }

    /// Efface une scène, si aucune automatisation ne l'utilise.
    pub(crate) async fn remove_scene(&self, id: i64) -> Result<(), ChangeRefused> {
        let _saving = self.saving.lock().await;
        let user = {
            let world = self.world();
            let mut automations = world.automations.values();
            automations
                .find(|automation| automation.scenes().contains(&SceneId(id)))
                .map(|automation| automation.name().to_owned())
        };
        if let Some(name) = user {
            return Err(ChangeRefused::SceneUsed(name));
        }
        let known = self.store().remove(Shelf::Scenes, id).await?;
        let (mut world, id) = (self.world(), SceneId(id));
        world.scenes.remove(&id);
        self.automations.tell(&mut world, News::Scene { id, scene: None });
        if known { Ok(()) } else { Err(ChangeRefused::Unknown) }
    }

    /// Lit les scènes, triées par numéro.
    pub(crate) fn scenes<T>(&self, read: impl Fn(i64, &Scene) -> T) -> Vec<T> {
        self.world().scenes.iter().map(|(id, scene)| read(id.0, scene)).collect()
    }

    /// Applique une scène et rend le nombre de réglages refusés.
    pub(crate) async fn run_scene(&self, id: i64) -> Result<usize, ChangeRefused> {
        let scene = self.world().scenes.get(&SceneId(id)).cloned().ok_or(ChangeRefused::Unknown)?;
        let mut refused = 0;
        for SceneCommand { device, command } in scene.commands() {
            if let Err(reason) = self.command(device.clone(), *command, None).await {
                tracing::warn!(scene = id, reason, "réglage d'une scène refusé");
                refused += 1;
            }
        }
        Ok(refused)
    }

    async fn save(&self, shelf: Shelf, id: Option<i64>, item: &impl Serialize) -> Result<i64, ChangeRefused> {
        match id {
            None => Ok(self.store().add(shelf, item).await?),
            Some(id) if self.store().change(shelf, id, item).await? => Ok(id),
            Some(_) => Err(ChangeRefused::Unknown),
        }
    }

    pub(crate) fn place(&self) -> Option<Place> {
        self.world().place.clone()
    }

    /// Change l'endroit de la maison, donc l'heure locale et le soleil.
    pub(crate) async fn set_place(&self, place: Place) -> Result<(), StoreError> {
        let _saving = self.saving.lock().await;
        self.store().save_place(&place).await?;
        let mut world = self.world();
        world.place = Some(place.clone());
        self.automations.tell(&mut world, News::Place(place));
        Ok(())
    }

    pub(crate) fn occupied(&self) -> Option<bool> {
        self.world().occupied
    }

    /// Suit les retours et les départs, enregistrés avec les comptes.
    pub(crate) fn set_occupied(&self, occupied: Option<bool>) {
        let mut world = self.world();
        if std::mem::replace(&mut world.occupied, occupied) == occupied {
            return;
        }
        self.automations.tell(&mut world, News::Presence(occupied));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn automation(name: &str, action: serde_json::Value) -> Automation {
        let trigger = json!({"on": "action", "device": "bouton", "action": "single"});
        serde_json::from_value(json!({"name": name, "triggers": [trigger], "actions": [action]})).unwrap()
    }

    fn scene(name: &str) -> Scene {
        let command = json!({"device": "lampe", "command": "set_power", "value": true});
        serde_json::from_value(json!({"name": name, "commands": [command]})).unwrap()
    }

    fn names(hub: &Hub) -> Vec<(i64, String)> {
        hub.automations(|id, automation| (id, automation.name().to_owned()))
    }

    #[tokio::test]
    async fn automations_and_scenes_survive_a_restart() {
        let path = std::env::temp_dir().join(format!("rusty-home-{}-automations.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), crate::Site::default()).unwrap().0;
        let named = |name| automation(name, json!({"do": "wait", "seconds": 1}));
        let hub = open();
        let first = hub.save_automation(None, named("A")).await.unwrap();
        let second = hub.save_automation(None, named("B")).await.unwrap();
        assert_eq!(hub.save_automation(Some(first), named("C")).await.unwrap(), first);
        hub.remove_automation(second).await.unwrap();
        assert!(matches!(hub.save_automation(Some(second), named("D")).await, Err(ChangeRefused::Unknown)));
        assert!(matches!(hub.remove_automation(second).await, Err(ChangeRefused::Unknown)));
        assert_eq!(names(&hub), [(1, "C".into())]);
        hub.store().connection().execute("INSERT INTO automation (definition) VALUES ('{')", []).unwrap();
        hub.save_scene(None, scene("Film")).await.unwrap();
        let paris: Place =
            serde_json::from_value(json!({"latitude": 48.86, "longitude": 2.35, "time_zone": "Europe/Paris"})).unwrap();
        hub.set_place(paris.clone()).await.unwrap();
        drop(hub);

        let hub = open();
        assert_eq!(names(&hub), [(1, "C".into())], "une définition illisible est ignorée");
        assert_eq!(hub.save_automation(None, named("E")).await.unwrap(), 4);
        assert_eq!(hub.scenes(|id, _| id), [1]);
        assert_eq!(hub.place(), Some(paris));
        drop(hub);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_used_scene_stays() {
        let hub = Hub::real(Arc::new(Store::open(":memory:".as_ref()).unwrap()), crate::Site::default()).unwrap().0;
        let film = automation("Soirée", json!({"do": "scene", "scene": 1}));
        assert!(matches!(hub.save_automation(None, film.clone()).await, Err(ChangeRefused::UnknownScene)));
        hub.save_scene(None, scene("Film")).await.unwrap();
        hub.save_automation(None, film).await.unwrap();
        assert!(matches!(hub.remove_scene(1).await, Err(ChangeRefused::SceneUsed(name)) if name == "Soirée"));
        assert_eq!(hub.run_scene(1).await.unwrap(), 1, "la lampe n'existe pas");
        hub.remove_automation(1).await.unwrap();
        hub.remove_scene(1).await.unwrap();
        assert!(matches!(hub.run_scene(1).await, Err(ChangeRefused::Unknown)));
    }

    #[tokio::test]
    async fn pending_waits_follow_their_automation() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let automation = automation("Attendre", json!({"do": "wait", "seconds": 60}));
        let id = store.add(Shelf::Automations, &automation).await.unwrap();
        let one = r#"{"runs":[{"index":1,"until":"2026-01-05T06:00:00Z"}],"held":[],"waiting":0}"#;
        let one: Pending = serde_json::from_str(one).unwrap();
        // La seconde a été effacée entre-temps.
        let all = AllPending::from([(AutomationId(id), one.clone()), (AutomationId(id + 1), one.clone())]);
        store.save_pending(all.clone()).await.unwrap();
        assert_eq!(store.pending().unwrap(), AllPending::from([(AutomationId(id), one)]));

        store.change(Shelf::Automations, id, &automation).await.unwrap();
        assert!(store.pending().unwrap().is_empty());
        store.save_pending(all).await.unwrap();
        store.remove(Shelf::Automations, id).await.unwrap();
        assert!(store.pending().unwrap().is_empty());
    }
}
