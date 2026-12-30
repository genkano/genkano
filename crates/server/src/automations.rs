//! Les automatisations : leur sauvegarde, leur horloge et l'envoi de leurs commandes.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::OptionalExtension;
use rusty_home_automation::{
    Automation, AutomationId, Calendar, Effect, Engine, House, Now, Origin, Pending, Place, Scene, SceneCommand,
    SceneId, Skip, Trace, Trial, Unplayable,
};
use rusty_home_model::{Command, DeviceId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until};

use crate::Hub;
use crate::store::{Store, StoreError};

/// Commandes en attente d'envoi. Au-delà, les suivantes sont perdues : la
/// maison ne s'arrête jamais pour attendre une automatisation.
const QUEUE: usize = 1024;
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

/// Le côté de la maison : elle annonce les commandes et le prochain réveil.
pub(crate) struct Automations {
    origin: Instant,
    orders: mpsc::Sender<Order>,
    wake: watch::Sender<Option<Instant>>,
    pending: watch::Sender<AllPending>,
}

/// L'autre côté, suivi par [`follow_automations`].
pub(crate) struct Orders {
    orders: mpsc::Receiver<Order>,
    wake: watch::Receiver<Option<Instant>>,
    pending: watch::Receiver<AllPending>,
}

impl Automations {
    pub(crate) fn new() -> (Self, Orders) {
        let (orders, received) = mpsc::channel(QUEUE);
        let (wake, woken) = watch::channel(None);
        let (pending, changed) = watch::channel(AllPending::new());
        (
            Self { origin: Instant::now(), orders, wake, pending },
            Orders { orders: received, wake: woken, pending: changed },
        )
    }

    pub(crate) fn now(&self) -> Now {
        let ms = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        Now { ms, wall: Timestamp::now() }
    }

    /// Transmet ce que le moteur demande, puis règle son prochain réveil.
    pub(crate) fn follow(&self, effects: Vec<Effect>, engine: &Engine) {
        for effect in effects {
            match effect {
                Effect::Started(id) => tracing::debug!(automation = id.0, "automatisation lancée"),
                Effect::Skipped(id, Skip::Busy) => tracing::debug!(automation = id.0, "déjà en cours"),
                Effect::Skipped(id, Skip::TooOften) => {
                    tracing::warn!(
                        automation = id.0,
                        "automatisation lancée trop souvent, suspendue quelques secondes"
                    );
                }
                Effect::MissingScene(id, scene) => {
                    tracing::warn!(automation = id.0, scene = scene.0, "scène introuvable");
                }
                Effect::Command { automation, origin, device, command } => {
                    if self.orders.try_send(Order { origin, automation, device, command }).is_err() {
                        tracing::error!(automation = automation.0, "commande perdue, trop d'autres attendent");
                    }
                }
            }
        }
        let next = engine.next_wake().map(|at_ms| self.origin + Duration::from_millis(at_ms));
        self.wake.send_if_modified(|wake| std::mem::replace(wake, next) != next);
        let pending = engine.pending();
        self.pending.send_if_modified(|known| {
            let changed = *known != pending;
            *known = pending;
            changed
        });
    }
}

/// Envoie les commandes et réveille le moteur, jusqu'à la fin de la maison.
pub(crate) async fn follow_automations(hub: Weak<Hub>, Orders { mut orders, mut wake, pending }: Orders) {
    if let Some(hub) = hub.upgrade() {
        tokio::spawn(save_pending(Arc::clone(hub.store()), pending));
    }
    loop {
        let next = *wake.borrow_and_update();
        let order = tokio::select! {
            order = orders.recv() => match order {
                Some(order) => Some(order),
                None => return,
            },
            changed = wake.changed() => match changed {
                Ok(()) => continue,
                Err(_) => return,
            },
            () = sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => None,
        };
        let Some(hub) = hub.upgrade() else { return };
        match order {
            None => hub.resume_automations(),
            Some(Order { origin, automation, device, command }) => {
                if let Err(reason) = hub.command(device.clone(), command, Some((automation, origin))).await {
                    tracing::warn!(automation = automation.0, reason, "commande d'une automatisation refusée");
                    hub.world().engine.failed(automation, origin, device, reason);
                }
            }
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
        world.with_engine(|engine, world| engine.set(AutomationId(id), automation, self.automations.now(), world));
        self.automations.follow(Vec::new(), &world.engine);
        Ok(id)
    }

    /// Arrête et efface une automatisation.
    pub(crate) async fn remove_automation(&self, id: i64) -> Result<(), ChangeRefused> {
        let _saving = self.saving.lock().await;
        let known = self.store().remove(Shelf::Automations, id).await?;
        self.world().engine.remove(AutomationId(id));
        if known { Ok(()) } else { Err(ChangeRefused::Unknown) }
    }

    /// Lit les automatisations, triées par numéro.
    pub(crate) fn automations<T>(&self, read: impl Fn(i64, &Automation) -> T) -> Vec<T> {
        self.world().engine.automations().map(|(id, automation)| read(id.0, automation)).collect()
    }

    /// Lit les dernières traces d'une automatisation, la plus récente d'abord.
    pub(crate) fn traces(&self, id: i64) -> Option<Vec<Trace>> {
        Some(self.world().engine.traces(AutomationId(id))?.rev().cloned().collect())
    }

    /// Joue une automatisation sur une copie de la maison, sans rien envoyer.
    pub(crate) fn play(&self, trial: Trial) -> Result<Trace, ChangeRefused> {
        let world = self.world();
        let refusal = |device: &DeviceId, command| match world.accepts(device, command) {
            Err(reason) => Some(reason),
            Ok(()) if world.available(device) == Some(false) => Some("l'appareil ne répond pas en ce moment".into()),
            Ok(()) => None,
        };
        Ok(world.engine.play(trial, Timestamp::now(), &*world, refusal)?)
    }

    /// Enregistre une scène. Sans numéro, elle est nouvelle.
    pub(crate) async fn save_scene(&self, id: Option<i64>, scene: Scene) -> Result<i64, ChangeRefused> {
        let _saving = self.saving.lock().await;
        let id = self.save(Shelf::Scenes, id, &scene).await?;
        self.world().scenes.insert(SceneId(id), scene);
        Ok(id)
    }

    /// Efface une scène, si aucune automatisation ne l'utilise.
    pub(crate) async fn remove_scene(&self, id: i64) -> Result<(), ChangeRefused> {
        let _saving = self.saving.lock().await;
        let user = {
            let world = self.world();
            let mut automations = world.engine.automations();
            automations
                .find(|(_, automation)| automation.scenes().contains(&SceneId(id)))
                .map(|(_, automation)| automation.name().to_owned())
        };
        if let Some(name) = user {
            return Err(ChangeRefused::SceneUsed(name));
        }
        let known = self.store().remove(Shelf::Scenes, id).await?;
        self.world().scenes.remove(&SceneId(id));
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
        world.engine.set_calendar(Calendar::from(&place), self.automations.now());
        world.place = Some(place);
        self.automations.follow(Vec::new(), &world.engine);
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
        let Some(occupied) = occupied else { return };
        let effects = world.with_engine(|engine, world| engine.presence(occupied, self.automations.now(), world));
        self.automations.follow(effects, &world.engine);
    }

    /// Reprend les automatisations dont l'attente est finie.
    fn resume_automations(&self) {
        let mut world = self.world();
        let effects = world.with_engine(|engine, world| engine.tick(self.automations.now(), world));
        self.automations.follow(effects, &world.engine);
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
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), None, crate::Site::default()).unwrap().0;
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
        let hub =
            Hub::real(Arc::new(Store::open(":memory:".as_ref()).unwrap()), None, crate::Site::default()).unwrap().0;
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
