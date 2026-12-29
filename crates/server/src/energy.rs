//! L'énergie consommée, appareil par appareil et heure par heure.
//!
//! Elle vient de la puissance moyenne de chaque tranche de l'historique. Une
//! tranche sans mesure ne compte pas : rien n'est deviné pendant une coupure.

use std::sync::Arc;

use rusqlite::{Connection, Transaction};
use rusty_home_model::{Capability, DeviceId};
use serde::{Deserialize, Serialize};

use crate::history::{SLOT_S, Slots};
use crate::store::{Store, StoreError};

pub(crate) const HOUR_S: i64 = 60 * 60;
/// Un mois jour par jour, ou une journée heure par heure, tiennent largement.
const MAX_EDGES: usize = 40;

/// Des durées qui se suivent : la fin de l'une est le début de la suivante.
///
/// L'interface les choisit, car elle connaît le fuseau horaire et le premier
/// jour de la semaine.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Edges(Vec<i64>);

impl TryFrom<String> for Edges {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        // Le nombre est vérifié avant de tout lire.
        if text.split(',').nth(MAX_EDGES).is_some() {
            return Err("trop de dates");
        }
        let edges: Vec<i64> =
            text.split(',').map(str::parse).collect::<Result<_, _>>().map_err(|_| "date illisible")?;
        if edges.len() < 2 {
            return Err("il faut au moins deux dates");
        }
        if !edges.is_sorted_by(|a, b| a < b) {
            return Err("les dates doivent se suivre");
        }
        Ok(Self(edges))
    }
}

/// L'énergie d'un appareil, en joules, pour chaque durée demandée.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Used {
    pub device: String,
    pub joules: Vec<i64>,
}

/// Ajoute l'énergie d'une tranche, avant que ses mesures soient écrites.
pub(crate) fn add_energy(change: &Transaction, at_s: i64, slots: &Slots) -> Result<(), StoreError> {
    // Une tranche déjà écrite est remplacée : seule la différence s'ajoute.
    let mut energy = change.prepare_cached(
        "INSERT INTO energy (series, at_s, joules)
         SELECT id, ?2 - ?2 % ?4,
             ?5 * (?3 - coalesce((SELECT mean FROM measure WHERE measure.at_s = ?2 AND series = id), 0))
         FROM series WHERE device = ?1 AND capability = 'consumption'
         ON CONFLICT DO UPDATE SET joules = joules + excluded.joules",
    )?;
    for ((device, capability), slot) in slots {
        if *capability == Capability::Consumption {
            energy.execute((device.as_str(), at_s, slot.mean(), HOUR_S, SLOT_S))?;
        }
    }
    Ok(())
}

fn read_energy(connection: &Connection, Edges(edges): &Edges) -> Result<Vec<Used>, StoreError> {
    let (Some(first), Some(last)) = (edges.first(), edges.last()) else { return Ok(Vec::new()) };
    // « CROSS JOIN » impose l'ordre : un appareil à la fois, dans l'ordre du temps.
    let mut query = connection.prepare_cached(
        "SELECT device, at_s, joules FROM series CROSS JOIN energy ON series = id
         WHERE capability = 'consumption' AND at_s >= ?1 AND at_s < ?2 ORDER BY id, at_s",
    )?;
    let mut rows = query.query((first, last))?;
    let mut all: Vec<Used> = Vec::new();
    while let Some(row) = rows.next()? {
        let device = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
        if all.last().is_none_or(|used| used.device != device) {
            all.push(Used { device: device.to_owned(), joules: vec![0; edges.len() - 1] });
        }
        let at_s: i64 = row.get(1)?;
        let index = edges.partition_point(|&edge| edge <= at_s) - 1;
        if let Some(joules) = all.last_mut().and_then(|used| used.joules.get_mut(index)) {
            *joules += row.get::<_, i64>(2)?;
        }
    }
    Ok(all)
}

impl Store {
    /// L'énergie de chaque appareil pendant les durées demandées.
    pub(crate) async fn energy(self: &Arc<Self>, edges: Edges) -> Result<Vec<Used>, StoreError> {
        self.run(move |connection| read_energy(connection, &edges)).await
    }

    /// Invente l'énergie passée de la maison simulée.
    pub(crate) fn save_past_energy(&self, past: &[(DeviceId, i64, i64)]) -> Result<(), StoreError> {
        let mut connection = self.connection();
        let change = connection.transaction()?;
        {
            let mut series = change
                .prepare_cached("INSERT OR IGNORE INTO series (device, capability) VALUES (?1, 'consumption')")?;
            let mut energy = change.prepare_cached(
                "INSERT OR IGNORE INTO energy (series, at_s, joules)
                 SELECT id, ?2, ?3 FROM series WHERE device = ?1 AND capability = 'consumption'",
            )?;
            for (device, at_s, joules) in past {
                series.execute([device.as_str()])?;
                energy.execute((device.as_str(), at_s, joules))?;
            }
        }
        Ok(change.commit()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Recorder, now_s};

    const START: i64 = 1_800_000_000;

    fn edges(text: &str) -> Result<Edges, &'static str> {
        text.to_owned().try_into()
    }

    async fn save(store: &Arc<Store>, device: &str, at_s: i64, watts: i64) {
        let mut recorder = Recorder::default();
        recorder.sample(at_s, vec![(DeviceId::new(device).unwrap(), Capability::Consumption, watts)]);
        let (at_s, slots) = recorder.sample(at_s + SLOT_S, vec![]).unwrap();
        store.save_slots(at_s, slots).await.unwrap();
    }

    #[test]
    fn edges_are_checked() {
        assert!(edges("0,3600").is_ok());
        for wrong in ["", "0", "0,", "3600,0", "5,5", "0,a", "99999999999999999999,1"] {
            assert!(edges(wrong).is_err(), "{wrong}");
        }
        let many = |count: i64| (0..count).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
        assert!(edges(&many(40)).is_ok());
        assert!(edges(&many(41)).is_err());
    }

    #[tokio::test]
    async fn energy_is_power_during_the_measured_time() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        // Une heure à 1 200 W, dont deux tranches seulement ont été mesurées.
        save(&store, "four", START, 1200).await;
        save(&store, "four", START + SLOT_S, 1200).await;
        save(&store, "four", START + HOUR_S, 60).await;
        save(&store, "lampe", START + HOUR_S, 10).await;
        // La même tranche écrite deux fois ne compte qu'une fois.
        save(&store, "four", START + HOUR_S, 100).await;

        let wanted = edges(&format!("{START},{},{}", START + HOUR_S, START + 2 * HOUR_S)).unwrap();
        let used = |device: &str, joules: &[i64]| Used { device: device.into(), joules: joules.into() };
        let all = store.energy(wanted.clone()).await.unwrap();
        assert_eq!(all, [used("four", &[720_000, 30_000]), used("lampe", &[0, 3000])]);

        // Le résumé des vieilles mesures ne change pas l'énergie.
        store.tidy_history(START + 40 * 24 * HOUR_S).await.unwrap();
        assert_eq!(store.energy(wanted.clone()).await.unwrap(), all);
        store.tidy_history(START + 3 * 365 * 24 * HOUR_S).await.unwrap();
        assert!(store.energy(wanted).await.unwrap().is_empty());
    }

    #[test]
    fn a_year_is_read_quickly() {
        let store = Store::open(":memory:".as_ref()).unwrap();
        let now = now_s();
        let now = now - now % HOUR_S;
        let past: Vec<_> = (0..20)
            .flat_map(|n| {
                let device = DeviceId::new(format!("prise-{n}")).unwrap();
                (0..365 * 24).map(move |hour| (device.clone(), now - hour * HOUR_S, 3600))
            })
            .collect();
        store.save_past_energy(&past).unwrap();
        let start = std::time::Instant::now();
        let wanted = edges(&format!("{},{now}", now - 364 * 24 * HOUR_S)).unwrap();
        let used = read_energy(&store.connection(), &wanted).unwrap();
        assert_eq!((used.len(), used[0].joules[0]), (20, 364 * 24 * 3600));
        assert!(start.elapsed().as_secs() < 2);
    }
}
