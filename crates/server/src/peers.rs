//! Les appareils du réseau de la maison confiés à une extension, comme un
//! téléviseur : leur ajout, leur code et leur adresse.

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use genkano_extension::{
    BluetoothAddress, BluetoothFound, BluetoothSetup, ExtensionId, Local, MAX_PEERS, Nearby, Peer, PeerFound,
    PeerIdentity, Peers, PeersSetup, Permissions, peer_answers, peers_found,
};
use genkano_link::{Request, RequestError, ShownCode};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::Hub;
use crate::esphome::host;
use crate::hub::{Source, Way};
use crate::store::{Store, StoreError};

/// Le temps d'une recherche : un appareil répond d'habitude en une seconde.
const SEARCH: Duration = Duration::from_secs(4);
/// Un relais doit d'abord être joint, et un appareil Bluetooth ne s'annonce pas en continu.
const LISTEN: Duration = Duration::from_secs(10);
const MAX_NAME: usize = 60;

/// Le genre d'appareils qu'une extension relie, d'après sa fiche.
pub(crate) enum Kinship {
    Local(Local),
    Bluetooth(Nearby),
}

impl Kinship {
    pub(crate) fn of(permissions: &Permissions) -> Option<Self> {
        let local = permissions.local().cloned().map(Self::Local);
        local.or_else(|| permissions.bluetooth().cloned().map(Self::Bluetooth))
    }

    pub(crate) fn way(&self) -> Way {
        match self {
            Self::Local(local) => Way { consent: local.consent(), bluetooth: false },
            Self::Bluetooth(_) => Way { consent: false, bluetooth: true },
        }
    }
}

/// Ce que reçoit une extension pour joindre ses appareils.
pub(crate) enum Acquainted {
    Local(PeersSetup),
    Bluetooth(BluetoothSetup),
}

/// Les appareils de chaque extension en marche, qui les suit.
pub(crate) type Lists = std::sync::Mutex<BTreeMap<ExtensionId, watch::Sender<Peers>>>;

fn lists(all: &Lists) -> MutexGuard<'_, BTreeMap<ExtensionId, watch::Sender<Peers>>> {
    all.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Un appareil à relier, tel qu'un administrateur le décrit.
#[derive(Deserialize)]
pub(crate) struct NewPeer {
    host: String,
    #[serde(default)]
    name: String,
}

/// L'appareil n'a pas été relié.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PeerRefused {
    #[error("La maison simulée n'a pas de vrais appareils.")]
    Simulated,
    #[error("Cette extension est arrêtée, ou ne relie pas d'appareils du réseau.")]
    Stopped,
    #[error("Écris l'adresse de l'appareil, comme 192.168.1.40 ou salon.local.")]
    InvalidHost,
    #[error("Écris l'adresse Bluetooth de l'appareil, comme c0:ff:ee:00:11:22.")]
    InvalidAddress,
    #[error("Ajoute d'abord un appareil ESPHome qui sert de relais Bluetooth, près de l'appareil.")]
    NoRelay,
    #[error(
        "Aucun relais n'entend cet appareil. Vérifie qu'il est allumé, près du relais, et qu'aucun téléphone n'y est connecté."
    )]
    Unheard,
    #[error("Choisis un nom de {MAX_NAME} caractères au plus.")]
    InvalidName,
    #[error("Cette extension relie déjà {MAX_PEERS} appareils. Retires-en un d'abord.")]
    TooMany,
    #[error("Aucun appareil de ce genre ne répond à cette adresse. Vérifie qu'il est allumé et sur le même réseau.")]
    Unreachable,
    #[error("Cet appareil n'est plus dans la maison.")]
    Unknown,
    #[error("{}", explained(*.0))]
    Unpaired(RequestError),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

/// Ce que la personne peut faire.
fn explained(error: RequestError) -> &'static str {
    match error {
        RequestError::InvalidCode => "Ce n'est pas le code affiché en ce moment. Relis-le sur l'écran de l'appareil.",
        RequestError::Offline | RequestError::NoAnswer => {
            "L'appareil ne répond pas. Vérifie qu'il est allumé, puis recommence."
        }
        RequestError::UnknownNode => "Cet appareil n'est plus dans la maison.",
        _ => "L'appareil a refusé la demande. Recommence, et accepte-la s'il la montre à l'écran.",
    }
}

/// Un appareil relié.
#[derive(Debug, Serialize)]
pub(crate) struct Added {
    address: String,
    name: String,
}

/// Un appareil trouvé sur le réseau.
#[derive(Debug, Serialize)]
pub(crate) struct Found {
    name: String,
    model: Option<String>,
    host: String,
    /// Il est déjà relié à cette adresse.
    added: bool,
}

/// Un appareil lu dans la base ou donné par une personne.
fn checked(NewPeer { host: written, name }: NewPeer) -> Result<Peer, PeerRefused> {
    let host = host(&written).ok_or(PeerRefused::InvalidHost)?;
    let name = name.trim();
    if name.chars().count() > MAX_NAME || name.contains(char::is_control) {
        return Err(PeerRefused::InvalidName);
    }
    let name =
        if name.is_empty() { host.trim_end_matches(".local").chars().take(MAX_NAME).collect() } else { name.into() };
    Ok(Peer { host, name })
}

/// Un nom annoncé vient d'un inconnu : il est coupé à la bonne longueur.
fn named(BluetoothFound { address, name }: BluetoothFound) -> PeerFound {
    let host = address.to_string();
    let name = name.map(|name| name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect::<String>());
    PeerFound { name: name.filter(|name| !name.trim().is_empty()).unwrap_or_else(|| host.clone()), model: None, host }
}

impl Hub {
    /// Les appareils d'une extension en marche, et ce qu'elle sait relier.
    fn peers(&self, id: &ExtensionId) -> Result<(Kinship, watch::Sender<Peers>), PeerRefused> {
        if self.world().is_simulated() {
            return Err(PeerRefused::Simulated);
        }
        let kinship = self.extensions.kinship(id).ok_or(PeerRefused::Stopped)?;
        let list = lists(&self.extensions.peers).get(id).cloned().ok_or(PeerRefused::Stopped)?;
        Ok((kinship, list))
    }

    /// Prépare ce qu'une extension reçoit pour joindre ses appareils.
    pub(crate) async fn acquaint(&self, id: &ExtensionId, kinship: &Kinship) -> Result<Option<Acquainted>, StoreError> {
        if self.world().is_simulated() {
            return Ok(None);
        }
        let identity = match kinship {
            Kinship::Local(local) if local.identity() => Some(self.store().identity(id.clone()).await?),
            _ => None,
        };
        // Un ajout en cours ne doit pas se perdre.
        let _saving = self.saving.lock().await;
        let peers = self.store().peers(id.clone()).await?;
        let mut all = lists(&self.extensions.peers);
        let sender = all.entry(id.clone()).or_insert_with(|| watch::Sender::new(Peers::default()));
        sender.send_replace(peers);
        let list = sender.subscribe();
        Ok(Some(match kinship {
            Kinship::Local(_) => Acquainted::Local(PeersSetup { list, identity }),
            Kinship::Bluetooth(_) => Acquainted::Bluetooth(BluetoothSetup { air: self.extensions.air().clone(), list }),
        }))
    }

    /// Les appareils Bluetooth de ce genre qu'un relais entend.
    async fn nearby(&self, nearby: &Nearby) -> Result<Vec<BluetoothFound>, PeerRefused> {
        let air = self.extensions.air();
        if air.has_boards() { Ok(air.found(nearby, LISTEN).await) } else { Err(PeerRefused::NoRelay) }
    }

    /// Relie un appareil. Le même, ajouté deux fois, change seulement de nom.
    pub(crate) async fn add_peer(&self, id: &ExtensionId, peer: NewPeer) -> Result<Added, PeerRefused> {
        let (kinship, list) = self.peers(id)?;
        let mut peer = checked(peer)?;
        match &kinship {
            Kinship::Local(local) if !peer_answers(local, &peer.host).await => return Err(PeerRefused::Unreachable),
            Kinship::Local(_) => {}
            Kinship::Bluetooth(nearby) => {
                let address: BluetoothAddress = peer.host.parse().map_err(|_| PeerRefused::InvalidAddress)?;
                // Un appareil déjà joint ne s'annonce plus : il peut quand même changer de nom.
                let known = list.borrow().values().any(|known| known.host == peer.host);
                if !known && !self.nearby(nearby).await?.iter().any(|found| found.address == address) {
                    return Err(PeerRefused::Unheard);
                }
                peer.host = address.to_string();
            }
        }
        let _saving = self.saving.lock().await;
        let mut peers = BTreeMap::clone(&list.borrow());
        if peers.len() >= MAX_PEERS && !peers.values().any(|known| known.host == peer.host) {
            return Err(PeerRefused::TooMany);
        }
        let address = self.store().save_peer(id.clone(), peer.clone()).await?;
        let added = Added { address: address.clone(), name: peer.name.clone() };
        peers.insert(address, peer);
        list.send_replace(Arc::new(peers));
        Ok(added)
    }

    /// Oublie un appareil et son adresse.
    pub(crate) async fn remove_peer(&self, id: &ExtensionId, address: &str) -> Result<(), PeerRefused> {
        let (_, list) = self.peers(id)?;
        let _saving = self.saving.lock().await;
        let mut peers = BTreeMap::clone(&list.borrow());
        peers.remove(address).ok_or(PeerRefused::Unknown)?;
        self.store().remove_peer(id.clone(), address.to_owned()).await?;
        list.send_replace(Arc::new(peers));
        Ok(())
    }

    /// Les appareils de ce genre qui se présentent sur le réseau de la maison.
    pub(crate) async fn find_peers(&self, id: &ExtensionId) -> Result<Vec<Found>, PeerRefused> {
        let (kinship, list) = self.peers(id)?;
        let found = match &kinship {
            Kinship::Local(local) => peers_found(local, SEARCH).await,
            Kinship::Bluetooth(nearby) => self.nearby(nearby).await?.into_iter().map(named).collect(),
        };
        let known = Peers::clone(&list.borrow());
        let added = |host: &str| known.values().any(|peer| peer.host.eq_ignore_ascii_case(host));
        let shown = |PeerFound { name, model, host }: PeerFound| Found { added: added(&host), name, model, host };
        Ok(found.into_iter().map(shown).collect())
    }

    /// Donne à un appareil le code qu'il affiche, ou lui en demande un nouveau.
    pub(crate) async fn pair_peer(
        &self,
        id: &ExtensionId,
        address: String,
        code: Option<String>,
    ) -> Result<(), PeerRefused> {
        self.peers(id)?;
        let code = code.as_deref().map(ShownCode::new).transpose().map_err(PeerRefused::Unpaired)?;
        let source = Source::from(id);
        let courier = self.extensions.courier(&source).ok_or(PeerRefused::Stopped)?;
        courier.request(Request::Pair { address, code }).await.map_err(PeerRefused::Unpaired)?;
        Ok(self.keep_memory(&source).await?)
    }

    /// Une extension retirée ne garde aucun appareil.
    pub(crate) fn forget_peers(&self, id: &ExtensionId) {
        lists(&self.extensions.peers).remove(id);
    }
}

impl Store {
    /// Les appareils d'une extension. Un appareil illisible n'arrête pas les autres.
    async fn peers(self: &Arc<Self>, extension: ExtensionId) -> Result<Peers, StoreError> {
        self.run(move |connection| {
            let mut query = connection.prepare("SELECT id, host, name FROM peer WHERE extension = ?1")?;
            let rows = query.query_map([extension.as_str()], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })?;
            let mut peers = BTreeMap::new();
            for row in rows {
                let (id, host, name) = row?;
                match checked(NewPeer { host, name }) {
                    Ok(peer) => drop(peers.insert(id.to_string(), peer)),
                    Err(_) => tracing::error!(appareil = id, "appareil illisible, ignoré"),
                }
            }
            Ok(Arc::new(peers))
        })
        .await
    }

    /// Enregistre un appareil et rend son identifiant.
    async fn save_peer(self: &Arc<Self>, extension: ExtensionId, peer: Peer) -> Result<String, StoreError> {
        self.run(move |connection| {
            let id: i64 = connection.query_row(
                "INSERT INTO peer (extension, host, name) VALUES (?1, ?2, ?3)
                 ON CONFLICT (extension, host) DO UPDATE SET name = excluded.name RETURNING id",
                (extension.as_str(), peer.host, peer.name),
                |row| row.get(0),
            )?;
            Ok(id.to_string())
        })
        .await
    }

    async fn remove_peer(self: &Arc<Self>, extension: ExtensionId, address: String) -> Result<(), StoreError> {
        self.run(move |connection| {
            let id: i64 = address.parse().unwrap_or(-1);
            connection.execute("DELETE FROM peer WHERE extension = ?1 AND id = ?2", (extension.as_str(), id))?;
            Ok(())
        })
        .await
    }

    /// Le certificat qu'une extension montre à ses appareils, créé la première fois.
    async fn identity(self: &Arc<Self>, extension: ExtensionId) -> Result<PeerIdentity, StoreError> {
        let id = extension.clone();
        let known = self.run(move |connection| {
            let read = |row: &rusqlite::Row<'_>| Ok(PeerIdentity { certificate: row.get(0)?, key: row.get(1)? });
            let query = "SELECT certificate, key FROM identity WHERE extension = ?1";
            Ok(connection.query_row(query, [id.as_str()], read).optional()?)
        });
        if let Some(known) = known.await? {
            return Ok(known);
        }
        // Le calcul dure parfois plusieurs secondes : la base reste libre pendant ce temps.
        let created = tokio::task::spawn_blocking(PeerIdentity::create).await.ok().flatten();
        let identity = created.ok_or(StoreError::Unexpected("aucune clé n'a pu être créée"))?;
        let saved = identity.clone();
        self.run(move |connection| {
            let PeerIdentity { certificate, key } = saved;
            connection.execute(
                "INSERT INTO identity (extension, certificate, key) VALUES (?1, ?2, ?3)",
                (extension.as_str(), certificate, key),
            )?;
            Ok(())
        })
        .await?;
        Ok(identity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> ExtensionId {
        ExtensionId::try_from(text.to_owned()).unwrap()
    }

    fn peer(host: &str, name: &str) -> Result<Peer, PeerRefused> {
        checked(NewPeer { host: host.into(), name: name.into() })
    }

    #[test]
    fn an_address_and_a_name_are_checked() {
        assert_eq!(peer(" Salon.local. ", " ").unwrap(), Peer { host: "salon.local".into(), name: "salon".into() });
        assert_eq!(peer("192.168.1.40", " Télé ").unwrap().name, "Télé");
        assert!(matches!(peer("https://salon", ""), Err(PeerRefused::InvalidHost)));
        for wrong in ["a\nb", &"a".repeat(61)] {
            assert!(matches!(peer("salon", wrong), Err(PeerRefused::InvalidName)));
        }
    }

    #[tokio::test]
    async fn peers_and_keys_survive_until_their_extension_leaves() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let (tv, cast) = (id("tv"), id("cast"));
        let first = store.save_peer(tv.clone(), peer("a.local", "A").unwrap()).await.unwrap();
        let other = store.save_peer(cast.clone(), peer("a.local", "A").unwrap()).await.unwrap();
        assert_ne!(first, other);
        assert_eq!(store.save_peer(tv.clone(), peer("a.local", "B").unwrap()).await.unwrap(), first);
        // Une autre extension ne peut pas le retirer.
        store.remove_peer(cast.clone(), first.clone()).await.unwrap();
        assert_eq!(store.peers(tv.clone()).await.unwrap()[&first].name, "B");
        store.remove_peer(tv.clone(), first.clone()).await.unwrap();
        assert!(store.peers(tv.clone()).await.unwrap().is_empty());
        // Un numéro ne resert jamais.
        assert_ne!(store.save_peer(tv.clone(), peer("a.local", "A").unwrap()).await.unwrap(), first);

        let identity = store.identity(tv.clone()).await.unwrap();
        assert_eq!(store.identity(tv.clone()).await.unwrap(), identity);
        store.remove_extension(&tv).await.unwrap();
        assert!(store.peers(tv.clone()).await.unwrap().is_empty());
        assert_eq!(store.peers(cast).await.unwrap().len(), 1);
        assert_ne!(store.identity(tv).await.unwrap(), identity);
    }
}
