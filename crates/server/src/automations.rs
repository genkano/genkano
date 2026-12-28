//! Les automatisations : leur sauvegarde, leur horloge et l'envoi de leurs commandes.

use std::sync::{Arc, Weak};
use std::time::Duration;

use rusty_home_automation::{Automation, AutomationId, Effect, Engine, Skip};
use rusty_home_model::{Command, DeviceId};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until};

use crate::Hub;
use crate::store::{Store, StoreError};

/// Commandes en attente d'envoi. Au-delà, les suivantes sont perdues : la
/// maison ne s'arrête jamais pour attendre une automatisation.
const QUEUE: usize = 1024;

/// Une commande demandée par une automatisation.
struct Order {
    automation: AutomationId,
    device: DeviceId,
    command: Command,
}

/// Le côté de la maison : elle annonce les commandes et le prochain réveil.
pub(crate) struct Automations {
    origin: Instant,
    orders: mpsc::Sender<Order>,
    wake: watch::Sender<Option<Instant>>,
}

/// L'autre côté, suivi par [`follow_automations`].
pub(crate) struct Orders {
    orders: mpsc::Receiver<Order>,
    wake: watch::Receiver<Option<Instant>>,
}

impl Automations {
    pub(crate) fn new() -> (Self, Orders) {
        let (orders, received) = mpsc::channel(QUEUE);
        let (wake, woken) = watch::channel(None);
        (Self { origin: Instant::now(), orders, wake }, Orders { orders: received, wake: woken })
    }

    /// L'heure du moteur, que les réglages de l'horloge ne touchent pas.
    pub(crate) fn now_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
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
                Effect::Command { automation, device, command } => {
                    if self.orders.try_send(Order { automation, device, command }).is_err() {
                        tracing::error!(automation = automation.0, "commande perdue, trop d'autres attendent");
                    }
                }
            }
        }
        let next = engine.next_wake().map(|at_ms| self.origin + Duration::from_millis(at_ms));
        self.wake.send_if_modified(|wake| std::mem::replace(wake, next) != next);
    }
}

/// Envoie les commandes et réveille le moteur, jusqu'à la fin de la maison.
pub(crate) async fn follow_automations(hub: Weak<Hub>, Orders { mut orders, mut wake }: Orders) {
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
            Some(Order { automation, device, command }) => {
                if let Err(reason) = hub.command(device, command).await {
                    tracing::warn!(automation = automation.0, reason, "commande d'une automatisation refusée");
                }
            }
        }
    }
}

impl Store {
    /// Les automatisations enregistrées. Une seule illisible n'empêche pas la
    /// maison de démarrer : elle reste dans le fichier, sans servir.
    pub(crate) fn automations(&self) -> Result<Vec<(AutomationId, Automation)>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare("SELECT id, definition FROM automation")?;
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut automations = Vec::new();
        for row in rows {
            let (id, definition): (i64, String) = row?;
            match serde_json::from_str(&definition) {
                Ok(automation) => automations.push((AutomationId(id), automation)),
                Err(error) => tracing::error!(automation = id, %error, "automatisation illisible, ignorée"),
            }
        }
        Ok(automations)
    }

    pub(crate) async fn add_automation(self: &Arc<Self>, automation: &Automation) -> Result<AutomationId, StoreError> {
        let definition = serde_json::to_string(automation)?;
        self.run(move |connection| {
            connection.execute("INSERT INTO automation (definition) VALUES (?1)", [definition])?;
            Ok(AutomationId(connection.last_insert_rowid()))
        })
        .await
    }

    pub(crate) async fn change_automation(
        self: &Arc<Self>,
        id: AutomationId,
        automation: &Automation,
    ) -> Result<bool, StoreError> {
        let definition = serde_json::to_string(automation)?;
        self.run(move |connection| {
            Ok(connection.execute("UPDATE automation SET definition = ?2 WHERE id = ?1", (id.0, definition))? > 0)
        })
        .await
    }

    pub(crate) async fn remove_automation(self: &Arc<Self>, id: AutomationId) -> Result<bool, StoreError> {
        self.run(move |connection| Ok(connection.execute("DELETE FROM automation WHERE id = ?1", [id.0])? > 0)).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn automation(name: &str) -> Automation {
        let trigger = json!({"on": "action", "device": "bouton", "action": "single"});
        serde_json::from_value(json!({"name": name, "triggers": [trigger], "actions": [{"do": "wait", "seconds": 1}]}))
            .unwrap()
    }

    fn names(hub: &Hub) -> Vec<(i64, String)> {
        hub.automations(|id, automation| (id.0, automation.name().to_owned()))
    }

    #[tokio::test]
    async fn automations_survive_a_restart() {
        let path = std::env::temp_dir().join(format!("rusty-home-{}-automations.db", std::process::id()));
        let open = || Hub::real(Arc::new(Store::open(&path).unwrap()), None, None).unwrap().0;
        let hub = open();
        let first = hub.add_automation(automation("A")).await.unwrap();
        let second = hub.add_automation(automation("B")).await.unwrap();
        assert!(hub.change_automation(first, automation("C")).await.unwrap());
        assert!(hub.remove_automation(second).await.unwrap());
        assert!(!hub.change_automation(second, automation("D")).await.unwrap());
        assert!(!hub.remove_automation(second).await.unwrap());
        assert_eq!(names(&hub), [(1, "C".into())]);
        hub.store().connection().execute("INSERT INTO automation (definition) VALUES ('{')", []).unwrap();
        drop(hub);

        let hub = open();
        assert_eq!(names(&hub), [(1, "C".into())], "une définition illisible est ignorée");
        assert_eq!(hub.add_automation(automation("E")).await.unwrap(), AutomationId(4));
        drop(hub);
        std::fs::remove_file(path).unwrap();
    }
}
