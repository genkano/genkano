//! Les appareils ESPHome : où les joindre, avec quelle clé, et leur ajout.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use genkano_extension::{
    ESPHOME_PORT, EsphomeBoard, EsphomeBoards, EsphomeError, EsphomeFound, EsphomeIdentity, EsphomeKey, MAX_BOARDS,
    esphome_found, esphome_identity,
};
use serde::{Deserialize, Serialize};

use crate::Hub;
use crate::extensions::ExtensionRefused;
use crate::store::{Store, StoreError};

/// Le temps d'une recherche : un appareil répond d'habitude en une seconde.
const SEARCH: Duration = Duration::from_secs(3);

/// Un appareil à joindre, tel qu'un administrateur le décrit.
#[derive(Deserialize)]
pub(crate) struct NewBoard {
    host: String,
    port: Option<u16>,
    /// Vide si l'appareil ne chiffre pas sa connexion.
    #[serde(default)]
    key: String,
}

/// L'appareil n'a pas été ajouté.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoardRefused {
    #[error("La maison simulée n'a pas d'appareil ESPHome.")]
    Simulated,
    #[error("Écris l'adresse de l'appareil, comme 192.168.1.40 ou ecran-salon.local.")]
    InvalidHost,
    #[error("Cette clé est incomplète. Copie-la en entier : 44 caractères, avec le signe = à la fin.")]
    InvalidKey,
    #[error("Il y a déjà {MAX_BOARDS} appareils ESPHome. Retires-en un d'abord.")]
    TooMany,
    #[error("Cet appareil n'est plus dans la maison.")]
    Unknown,
    #[error("{}", explained(*.0))]
    Unlinked(EsphomeError),
    #[error(transparent)]
    Extension(#[from] ExtensionRefused),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

/// Ce que la personne peut faire.
fn explained(error: EsphomeError) -> &'static str {
    match error {
        EsphomeError::Unreachable | EsphomeError::Closed => {
            "Aucun appareil ESPHome ne répond à cette adresse. Vérifie qu'il est allumé et sur le même réseau."
        }
        EsphomeError::NeedsKey => "Cet appareil demande sa clé de chiffrement. Elle est dans son fichier ESPHome.",
        EsphomeError::WrongKey => "Cette clé n'est pas celle de l'appareil.",
        EsphomeError::NotEncrypted => "Cet appareil ne chiffre pas sa connexion. Laisse la clé vide.",
        EsphomeError::WantsPassword => {
            "Cet appareil demande un mot de passe, ce qu'ESPHome a abandonné. Mets-le à jour avec une clé de chiffrement."
        }
        EsphomeError::NotEsphome | EsphomeError::Another => {
            "Ce qui répond à cette adresse n'est pas un appareil ESPHome."
        }
    }
}

/// Le nom ou l'adresse d'un appareil, tel qu'une personne l'écrit.
pub(crate) fn host(written: &str) -> Option<String> {
    let host = written.trim().trim_end_matches('.');
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
    let valid = !host.is_empty() && host.len() <= 253 && host.chars().all(known);
    valid.then(|| host.to_ascii_lowercase())
}

impl TryFrom<NewBoard> for EsphomeBoard {
    type Error = BoardRefused;

    fn try_from(NewBoard { host, port, key }: NewBoard) -> Result<Self, BoardRefused> {
        let host = self::host(&host).ok_or(BoardRefused::InvalidHost)?;
        let port = port.unwrap_or(ESPHOME_PORT);
        if port == 0 {
            return Err(BoardRefused::InvalidHost);
        }
        let key = key.trim();
        let key =
            if key.is_empty() { None } else { Some(key.parse::<EsphomeKey>().map_err(|_| BoardRefused::InvalidKey)?) };
        Ok(Self { host, port, key })
    }
}

/// Un appareil ajouté.
#[derive(Debug, Serialize)]
pub(crate) struct Added {
    address: String,
    name: String,
}

/// Un appareil trouvé sur le réseau.
#[derive(Debug, Serialize)]
pub(crate) struct Found {
    address: Option<String>,
    name: String,
    host: String,
    port: u16,
    encrypted: bool,
}

impl From<EsphomeFound> for Found {
    fn from(EsphomeFound { address, name, host, port, encrypted }: EsphomeFound) -> Self {
        Self { address, name, host, port, encrypted }
    }
}

impl Hub {
    /// Joint un appareil, puis le garde. Le même appareil ajouté deux fois
    /// change seulement d'adresse et de clé.
    pub(crate) async fn add_esphome(self: &Arc<Self>, board: NewBoard) -> Result<Added, BoardRefused> {
        if self.world().is_simulated() {
            return Err(BoardRefused::Simulated);
        }
        let board = EsphomeBoard::try_from(board)?;
        let EsphomeIdentity { address, name } = esphome_identity(&board).await.map_err(BoardRefused::Unlinked)?;
        {
            let _saving = self.saving.lock().await;
            let boards = EsphomeBoards::clone(&self.extensions.boards.borrow());
            if boards.len() >= MAX_BOARDS && !boards.contains_key(&address) {
                return Err(BoardRefused::TooMany);
            }
            self.store().save_esphome(address.clone(), board.clone()).await?;
            let mut boards = BTreeMap::clone(&boards);
            boards.insert(address.clone(), board);
            self.extensions.boards.send_replace(Arc::new(boards));
        }
        self.start_esphome().await?;
        Ok(Added { address, name })
    }

    /// Oublie un appareil, son adresse et sa clé.
    pub(crate) async fn remove_esphome(&self, address: &str) -> Result<(), BoardRefused> {
        let _saving = self.saving.lock().await;
        let mut boards = BTreeMap::clone(&self.extensions.boards.borrow());
        boards.remove(address).ok_or(BoardRefused::Unknown)?;
        self.store().remove_esphome(address.to_owned()).await?;
        self.extensions.boards.send_replace(Arc::new(boards));
        Ok(())
    }

    /// Les appareils qui se présentent sur le réseau de la maison.
    pub(crate) async fn find_esphome(&self) -> Result<Vec<Found>, BoardRefused> {
        if self.world().is_simulated() {
            return Err(BoardRefused::Simulated);
        }
        Ok(esphome_found(SEARCH).await.into_iter().map(Into::into).collect())
    }
}

impl Store {
    /// Les appareils enregistrés. Un appareil illisible n'arrête pas les autres.
    pub(crate) fn esphome(&self) -> Result<EsphomeBoards, StoreError> {
        let connection = self.connection();
        let mut query = connection.prepare("SELECT board, host, port, key FROM esphome")?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get(2)?, row.get::<_, Option<String>>(3)?))
        })?;
        let mut boards = BTreeMap::new();
        for row in rows {
            let (address, host, port, key) = row?;
            match EsphomeBoard::try_from(NewBoard { host, port: Some(port), key: key.unwrap_or_default() }) {
                Ok(board) => drop(boards.insert(address, board)),
                Err(_) => tracing::error!(appareil = address, "appareil ESPHome illisible, ignoré"),
            }
        }
        Ok(Arc::new(boards))
    }

    async fn save_esphome(self: &Arc<Self>, address: String, board: EsphomeBoard) -> Result<(), StoreError> {
        self.run(move |connection| {
            let EsphomeBoard { host, port, key } = board;
            let key = key.map(|key| key.written());
            connection.execute(
                "INSERT OR REPLACE INTO esphome (board, host, port, key) VALUES (?1, ?2, ?3, ?4)",
                (address, host, port, key),
            )?;
            Ok(())
        })
        .await
    }

    async fn remove_esphome(self: &Arc<Self>, address: String) -> Result<(), StoreError> {
        self.run(move |connection| {
            connection.execute("DELETE FROM esphome WHERE board = ?1", [address])?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "cnVzdHktaG9tZS1lc3NhaS1lY3Jhbi1jbGUtMzJvY3Q=";

    fn board(host: &str, key: &str) -> Result<EsphomeBoard, BoardRefused> {
        NewBoard { host: host.into(), port: None, key: key.into() }.try_into()
    }

    #[test]
    fn an_address_and_a_key_are_checked() {
        let read = board(" Ecran-Salon.local. ", KEY).unwrap();
        assert_eq!((read.host.as_str(), read.port), ("ecran-salon.local", 6053));
        assert!(board("192.168.1.40", " ").unwrap().key.is_none());
        assert!(board("fe80::1", "").is_ok());
        for wrong in ["", "http://ecran", "écran", "a b", &"a".repeat(254)] {
            assert!(matches!(board(wrong, ""), Err(BoardRefused::InvalidHost)), "{wrong}");
        }
        assert!(matches!(board("ecran", &KEY[..40]), Err(BoardRefused::InvalidKey)));
    }

    #[tokio::test]
    async fn boards_survive_a_restart() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        assert!(store.esphome().unwrap().is_empty());
        for host in ["ancien", "nouveau"] {
            store.save_esphome("7c:9e:bd:00:11:22".into(), board(host, KEY).unwrap()).await.unwrap();
        }
        store.save_esphome("7c:9e:bd:00:11:33".into(), board("ouvert", "").unwrap()).await.unwrap();
        store.connection().execute("INSERT INTO esphome VALUES ('x', 'x', 6053, 'abîmée')", []).unwrap();
        let boards = store.esphome().unwrap();
        assert_eq!(boards.len(), 2);
        assert_eq!(boards["7c:9e:bd:00:11:22"], board("nouveau", KEY).unwrap());
        store.remove_esphome("7c:9e:bd:00:11:22".into()).await.unwrap();
        assert_eq!(store.esphome().unwrap().len(), 1);
    }
}
