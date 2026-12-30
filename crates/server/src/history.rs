//! L'historique des mesures : une ligne par mesure toutes les cinq minutes.
//!
//! Les valeurs sont relevées en mémoire puis écrites en une seule fois, pour ne
//! pas user une carte SD. Une coupure perd donc cinq minutes au plus.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use rusty_home_extension::Measure;
use rusty_home_model::{Capability, DeviceId, State};
use serde::{Deserialize, Serialize};
use tokio::time::{MissedTickBehavior, interval};

use crate::Hub;
use crate::energy::{HOUR_S, add_energy};
use crate::store::{Store, StoreError};

const DAY_S: i64 = 24 * HOUR_S;
/// La durée résumée par une ligne.
pub(crate) const SLOT_S: i64 = 5 * 60;
/// Temps entre deux relevés.
const SAMPLE: Duration = Duration::from_secs(10);
/// Au-delà, une seule ligne par heure.
const DETAIL_S: i64 = 31 * DAY_S;
/// Au-delà, plus rien.
const KEEP_S: i64 = 2 * 365 * DAY_S;

/// Une mesure relevée, dans l'unité brute du modèle.
pub(crate) type Sample = (DeviceId, Capability, i64);

/// Le nom d'une mesure gardée dans l'historique, ou `None` pour le reste.
pub(crate) fn recorded(capability: Capability) -> Option<&'static str> {
    match capability {
        Capability::Temperature => Some("temperature"),
        Capability::Humidity => Some("humidity"),
        Capability::Consumption => Some("consumption"),
        _ => None,
    }
}

/// La valeur brute d'une mesure gardée dans l'historique.
pub(crate) fn measured(state: State) -> Option<i64> {
    match state {
        State::Temperature(value) => Some(value.get().into()),
        State::Humidity(value) => Some(value.get().into()),
        State::Consumption(value) => Some(value.get().into()),
        _ => None,
    }
}

/// Les relevés d'une mesure pendant une tranche de cinq minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    low: i64,
    high: i64,
    sum: i64,
    count: i64,
}

impl Slot {
    pub(crate) fn mean(self) -> i64 {
        // Arrondi au plus proche, y compris sous zéro.
        (2 * self.sum + self.count).div_euclid(2 * self.count)
    }
}

/// Les mesures d'une tranche.
pub(crate) type Slots = BTreeMap<(DeviceId, Capability), Slot>;

/// La tranche en cours.
#[derive(Default)]
pub(crate) struct Recorder {
    at_s: i64,
    slots: Slots,
}

impl Recorder {
    /// Ajoute un relevé. Rend la tranche précédente quand elle est terminée.
    pub(crate) fn sample(&mut self, now_s: i64, measures: Vec<Sample>) -> Option<(i64, Slots)> {
        let at_s = now_s - now_s.rem_euclid(SLOT_S);
        let finished = (at_s != self.at_s).then(|| (self.at_s, std::mem::take(&mut self.slots)));
        self.at_s = at_s;
        for (device, capability, value) in measures {
            let slot =
                self.slots.entry((device, capability)).or_insert(Slot { low: value, high: value, sum: 0, count: 0 });
            slot.low = slot.low.min(value);
            slot.high = slot.high.max(value);
            slot.sum += value;
            slot.count += 1;
        }
        finished.filter(|(_, slots)| !slots.is_empty())
    }
}

/// Relève les mesures tant que la maison existe.
pub(crate) async fn record(hub: Weak<Hub>) {
    let mut clock = interval(SAMPLE);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut recorder = Recorder::default();
    let mut tidied = None;
    loop {
        clock.tick().await;
        let Some(hub) = hub.upgrade() else { return };
        let now_s = now_s();
        let Some((at_s, slots)) = recorder.sample(now_s, hub.measures()) else { continue };
        let store = hub.store();
        if let Err(error) = store.save_slots(at_s, slots).await {
            tracing::error!(%error, "historique non enregistré");
        }
        let today = now_s / DAY_S;
        if tidied != Some(today) {
            match store.tidy_history(now_s).await {
                Ok(()) => tidied = Some(today),
                Err(error) => tracing::error!(%error, "historique non réduit"),
            }
        }
    }
}

pub(crate) fn now_s() -> i64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX)
}

/// La durée montrée par une courbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Period {
    Day,
    Week,
    Month,
}

impl Period {
    /// La durée, et celle d'un point : environ 300 points par courbe.
    fn seconds(self) -> (i64, i64) {
        match self {
            Self::Day => (DAY_S, SLOT_S),
            Self::Week => (7 * DAY_S, HOUR_S / 2),
            Self::Month => (30 * DAY_S, 2 * HOUR_S),
        }
    }
}

/// Une courbe pour l'interface. Une durée sans mesure n'a pas de point.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Curve {
    pub start_s: i64,
    pub end_s: i64,
    pub step_s: i64,
    /// Début du point, puis valeurs la plus basse, moyenne et la plus haute.
    pub points: Vec<(i64, i64, i64, i64)>,
}

fn write_slots(connection: &mut Connection, at_s: i64, slots: &Slots) -> Result<(), StoreError> {
    let change = connection.transaction()?;
    {
        let mut series = change.prepare_cached("INSERT OR IGNORE INTO series (device, capability) VALUES (?1, ?2)")?;
        // Une horloge remise à l'heure peut repasser par la même tranche.
        let mut measure = change.prepare_cached(
            "INSERT OR REPLACE INTO measure (at_s, series, low, high, mean)
             SELECT ?3, id, ?4, ?5, ?6 FROM series WHERE device = ?1 AND capability = ?2",
        )?;
        for (device, capability) in slots.keys() {
            let Some(name) = recorded(*capability) else { continue };
            series.execute((device.as_str(), name))?;
        }
        add_energy(&change, at_s, slots)?;
        for ((device, capability), slot) in slots {
            let Some(name) = recorded(*capability) else { continue };
            measure.execute((device.as_str(), name, at_s, slot.low, slot.high, slot.mean()))?;
        }
    }
    Ok(change.commit()?)
}

impl Store {
    /// Écrit une tranche terminée.
    pub(crate) async fn save_slots(self: &Arc<Self>, at_s: i64, slots: Slots) -> Result<(), StoreError> {
        self.run(move |connection| write_slots(connection, at_s, &slots)).await
    }

    /// Écrit une tranche avant le démarrage du serveur, quand rien n'attend.
    pub(crate) fn save_slots_now(&self, at_s: i64, slots: &Slots) -> Result<(), StoreError> {
        write_slots(&mut self.connection(), at_s, slots)
    }

    /// Résume les vieilles mesures par heure et oublie les plus anciennes.
    pub(crate) async fn tidy_history(self: &Arc<Self>, now_s: i64) -> Result<(), StoreError> {
        let detailed = now_s - DETAIL_S;
        let detailed = detailed - detailed.rem_euclid(HOUR_S);
        self.run(move |connection| {
            let change = connection.transaction()?;
            change.execute("DELETE FROM measure WHERE at_s < ?1", [now_s - KEEP_S])?;
            change.execute("DELETE FROM energy WHERE at_s < ?1", [now_s - KEEP_S])?;
            // Les heures déjà résumées ne sont pas réécrites.
            let first: Option<i64> = change.query_row(
                "SELECT min(at_s) FROM measure WHERE at_s < ?1 AND at_s % ?2 <> 0",
                (detailed, HOUR_S),
                |row| row.get(0),
            )?;
            if let Some(first) = first {
                let first = first - first.rem_euclid(HOUR_S);
                change.execute(
                    "INSERT OR REPLACE INTO measure (at_s, series, low, high, mean)
                     SELECT at_s - at_s % ?3, series, min(low), max(high), CAST(round(avg(mean)) AS INTEGER)
                     FROM measure WHERE at_s >= ?1 AND at_s < ?2 GROUP BY 1, 2",
                    (first, detailed, HOUR_S),
                )?;
                change.execute(
                    "DELETE FROM measure WHERE at_s >= ?1 AND at_s < ?2 AND at_s % ?3 <> 0",
                    (first, detailed, HOUR_S),
                )?;
            }
            change.execute(
                "DELETE FROM series WHERE id NOT IN (SELECT DISTINCT series FROM measure)
                 AND NOT EXISTS (SELECT 1 FROM energy WHERE series = id)",
                [],
            )?;
            Ok(change.commit()?)
        })
        .await
    }

    /// Les mesures d'un appareil jusqu'à maintenant.
    pub(crate) async fn curve(
        self: &Arc<Self>,
        device: DeviceId,
        measure: &'static str,
        period: Period,
        now_s: i64,
    ) -> Result<Curve, StoreError> {
        let (length, step_s) = period.seconds();
        let start_s = now_s - length;
        let start_s = start_s - start_s.rem_euclid(step_s);
        let points = self.measures(device, measure, start_s..now_s + 1, step_s).await?;
        let points = points.into_iter().map(|Measure { at_s, low, mean, high }| (at_s, low, mean, high)).collect();
        Ok(Curve { start_s, end_s: now_s, step_s, points })
    }

    /// Une mesure, par tranches de `step_s` secondes depuis le début demandé.
    pub(crate) async fn measures(
        self: &Arc<Self>,
        device: DeviceId,
        measure: &'static str,
        range: Range<i64>,
        step_s: i64,
    ) -> Result<Vec<Measure>, StoreError> {
        self.run(move |connection| {
            let mut query = connection.prepare_cached(
                "SELECT at_s - (at_s - ?2) % ?1, min(low), CAST(round(avg(mean)) AS INTEGER), max(high) FROM measure
                 WHERE at_s >= ?2 AND at_s < ?3
                   AND series = (SELECT id FROM series WHERE device = ?4 AND capability = ?5)
                 GROUP BY 1 ORDER BY 1",
            )?;
            let points = query
                .query_map((step_s, range.start, range.end, device.as_str(), measure), |row| {
                    Ok(Measure { at_s: row.get(0)?, low: row.get(1)?, mean: row.get(2)?, high: row.get(3)? })
                })?
                .collect::<Result<_, _>>()?;
            Ok(points)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_800_000_000;

    fn lamp() -> DeviceId {
        DeviceId::new("salon/lampe").unwrap()
    }

    fn store() -> Arc<Store> {
        Arc::new(Store::open(":memory:".as_ref()).unwrap())
    }

    async fn save(store: &Arc<Store>, at_s: i64, value: i64) {
        let slot = Slot { low: value - 1, high: value + 1, sum: value, count: 1 };
        store.save_slots(at_s, BTreeMap::from([((lamp(), Capability::Temperature), slot)])).await.unwrap();
    }

    #[test]
    fn a_slot_ends_with_the_next_one() {
        let mut recorder = Recorder::default();
        let measure = |value| vec![(lamp(), Capability::Temperature, value)];
        assert_eq!(recorder.sample(START, measure(200)), None);
        assert_eq!(recorder.sample(START + 10, measure(-3)), None);
        let (at_s, slots) = recorder.sample(START + SLOT_S, vec![]).unwrap();
        assert_eq!(at_s, START);
        let slot = slots[&(lamp(), Capability::Temperature)];
        assert_eq!((slot.low, slot.mean(), slot.high), (-3, 99, 200));
        // Sans mesure, rien n'est écrit : la courbe montre un trou.
        assert_eq!(recorder.sample(START + 2 * SLOT_S, vec![]), None);
    }

    #[test]
    fn a_mean_is_rounded_to_the_nearest() {
        let mean = |sum, count| Slot { low: 0, high: 0, sum, count }.mean();
        assert_eq!((mean(5, 3), mean(4, 3), mean(-5, 3), mean(-4, 3)), (2, 1, -2, -1));
    }

    #[tokio::test]
    async fn a_curve_groups_the_slots() {
        let store = store();
        for (offset, value) in [(0, 200), (SLOT_S, 210), (HOUR_S, 220)] {
            save(&store, START + offset, value).await;
        }
        let now = START + HOUR_S + 60;
        let curve = |period| store.curve(lamp(), "temperature", period, now);
        assert_eq!(curve(Period::Day).await.unwrap().points.len(), 3);
        let week = curve(Period::Week).await.unwrap();
        assert_eq!(week.points, [(START, 199, 205, 211), (START + HOUR_S, 219, 220, 221)]);
        let none = store.curve(lamp(), "humidity", Period::Day, now).await.unwrap();
        assert!(none.points.is_empty());
    }

    #[tokio::test]
    async fn old_measures_are_reduced_then_forgotten() {
        let store = store();
        for offset in 0..24 {
            save(&store, START + offset * SLOT_S, 200 + offset).await;
        }
        let rows = || async {
            store
                .run(|connection| {
                    let mut query = connection.prepare("SELECT at_s, low, mean, high FROM measure ORDER BY at_s")?;
                    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
                    Ok(rows.collect::<Result<Vec<(i64, i64, i64, i64)>, _>>()?)
                })
                .await
                .unwrap()
        };
        store.tidy_history(START + DAY_S).await.unwrap();
        assert_eq!(rows().await.len(), 24);
        let hours = [(START, 199, 206, 212), (START + HOUR_S, 211, 218, 224)];
        for _ in 0..2 {
            store.tidy_history(START + DETAIL_S + 2 * HOUR_S).await.unwrap();
            assert_eq!(rows().await, hours);
        }
        store.tidy_history(START + KEEP_S + DAY_S).await.unwrap();
        assert!(rows().await.is_empty());
    }
}
