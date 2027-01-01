//! La sauvegarde sur disque, dans un fichier SQLite.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use genkano_model::{DeviceId, Plan, Theme};
use rusqlite::{Connection, ErrorCode, OptionalExtension};
use thiserror::Error;

use crate::details::Details;

pub(crate) const VERSION: i64 = 17;

/// La sauvegarde ne peut pas être lue ou écrite.
#[derive(Debug, Error)]
pub enum StoreError {
    /// SQLite a refusé l'opération.
    #[error("sauvegarde : {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Le fichier est endommagé ou n'est pas une sauvegarde.
    #[error(
        "la sauvegarde {0} est illisible ({1}).\n\
         Elle n'a pas été modifiée. Remettre une copie, ou déplacer ce fichier pour repartir d'une maison vide."
    )]
    Damaged(PathBuf, rusqlite::Error),
    /// Le plan enregistré est illisible.
    #[error("plan enregistré illisible : {0}")]
    Plan(#[from] serde_json::Error),
    /// Le fichier vient d'une version plus récente de Genkano.
    #[error("la sauvegarde vient d'une version plus récente de Genkano (format {0})")]
    Newer(i64),
    /// Le fichier ne peut pas être créé.
    #[error("fichier de sauvegarde : {0}")]
    File(#[from] std::io::Error),
    /// Le contenu n'est pas celui d'une maison.
    #[error("contenu inattendu : {0}")]
    Unexpected(&'static str),
    /// Le serveur s'arrête pendant l'opération.
    #[error("sauvegarde interrompue")]
    Interrupted,
}

/// Le fichier de sauvegarde.
pub struct Store(Mutex<Connection>);

impl Store {
    /// Ouvre la sauvegarde, ou la crée.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::prepare(path).map_err(|error| match error {
            StoreError::Sqlite(cause)
                if matches!(cause.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)) =>
            {
                StoreError::Damaged(path.to_owned(), cause)
            }
            error => error,
        })
    }

    fn prepare(path: &Path) -> Result<Self, StoreError> {
        // Le fichier contient les mots de passe hachés : seul son propriétaire le lit.
        if path != Path::new(":memory:") {
            private_file(path)?;
        }
        let mut connection = Connection::open(path)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > VERSION {
            return Err(StoreError::Newer(version));
        }
        if version < 1 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE plan (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    revision INTEGER NOT NULL,
                    data TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 1;",
            )?;
            change.commit()?;
        }
        if version < 2 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE account (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                    password TEXT NOT NULL,
                    role TEXT NOT NULL CHECK (role IN ('admin', 'member'))
                ) STRICT;
                CREATE TABLE session (
                    token BLOB PRIMARY KEY,
                    account INTEGER NOT NULL REFERENCES account (id) ON DELETE CASCADE,
                    used_at_s INTEGER NOT NULL
                ) STRICT, WITHOUT ROWID;
                PRAGMA user_version = 2;",
            )?;
            change.commit()?;
        }
        if version < 3 {
            let change = connection.transaction()?;
            // Rangées par date, les mesures d'une tranche s'écrivent côte à côte.
            change.execute_batch(
                "CREATE TABLE series (
                    id INTEGER PRIMARY KEY,
                    device TEXT NOT NULL,
                    capability TEXT NOT NULL,
                    UNIQUE (device, capability)
                ) STRICT;
                CREATE TABLE measure (
                    at_s INTEGER NOT NULL,
                    series INTEGER NOT NULL REFERENCES series (id),
                    low INTEGER NOT NULL,
                    high INTEGER NOT NULL,
                    mean INTEGER NOT NULL,
                    PRIMARY KEY (at_s, series)
                ) STRICT, WITHOUT ROWID;
                PRAGMA user_version = 3;",
            )?;
            change.commit()?;
        }
        if version < 4 {
            let change = connection.transaction()?;
            // Un numéro ne resert pas : il ne désigne jamais une autre automatisation.
            change.execute_batch(
                "CREATE TABLE automation (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    definition TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 4;",
            )?;
            change.commit()?;
        }
        if version < 5 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE scene (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    definition TEXT NOT NULL
                ) STRICT;
                CREATE TABLE place (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    data TEXT NOT NULL
                ) STRICT;
                ALTER TABLE account ADD COLUMN home INTEGER NOT NULL DEFAULT 1 CHECK (home IN (0, 1));
                PRAGMA user_version = 5;",
            )?;
            change.commit()?;
        }
        if version < 6 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE pending (
                    automation INTEGER PRIMARY KEY REFERENCES automation (id) ON DELETE CASCADE,
                    data TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 6;",
            )?;
            change.commit()?;
        }
        if version < 7 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE theme (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    data TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 7;",
            )?;
            change.commit()?;
        }
        if version < 8 {
            let change = connection.transaction()?;
            // Sans propriétaire, un tableau est celui de toute la maison.
            change.execute_batch(
                "CREATE TABLE board (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    owner INTEGER REFERENCES account (id) ON DELETE CASCADE,
                    definition TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 8;",
            )?;
            change.commit()?;
        }
        if version < 9 {
            let change = connection.transaction()?;
            // Sans accord, une extension est gardée mais ne démarre pas.
            change.execute_batch(
                "CREATE TABLE extension (
                    id TEXT PRIMARY KEY,
                    granted TEXT,
                    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
                    program BLOB NOT NULL
                ) STRICT;
                PRAGMA user_version = 9;",
            )?;
            change.commit()?;
        }
        if version < 10 {
            let change = connection.transaction()?;
            change.execute_batch(
                "ALTER TABLE extension ADD COLUMN data BLOB NOT NULL DEFAULT x'';
                PRAGMA user_version = 10;",
            )?;
            change.commit()?;
        }
        if version < 11 {
            let change = connection.transaction()?;
            // L'énergie de chaque heure. Celle des mesures déjà prises, une par
            // cinq minutes, se calcule une fois pour toutes.
            change.execute_batch(
                "CREATE TABLE energy (
                    series INTEGER NOT NULL REFERENCES series (id),
                    at_s INTEGER NOT NULL,
                    joules INTEGER NOT NULL,
                    PRIMARY KEY (series, at_s)
                ) STRICT, WITHOUT ROWID;
                INSERT INTO energy (series, at_s, joules)
                    SELECT series, at_s - at_s % 3600, 300 * sum(mean) FROM measure
                    WHERE series IN (SELECT id FROM series WHERE capability = 'consumption')
                    GROUP BY 1, 2;
                PRAGMA user_version = 11;",
            )?;
            change.commit()?;
        }
        if version < 12 {
            let change = connection.transaction()?;
            // Sans clé, l'appareil ne chiffre pas sa connexion.
            change.execute_batch(
                "CREATE TABLE esphome (
                    board TEXT PRIMARY KEY,
                    host TEXT NOT NULL,
                    port INTEGER NOT NULL,
                    key TEXT
                ) STRICT;
                PRAGMA user_version = 12;",
            )?;
            change.commit()?;
        }
        if version < 13 {
            let change = connection.transaction()?;
            // Un numéro ne resert pas : il ne désigne jamais un autre appareil.
            change.execute_batch(
                "CREATE TABLE peer (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    extension TEXT NOT NULL,
                    host TEXT NOT NULL,
                    name TEXT NOT NULL,
                    UNIQUE (extension, host)
                ) STRICT;
                CREATE TABLE identity (
                    extension TEXT PRIMARY KEY,
                    certificate BLOB NOT NULL,
                    key BLOB NOT NULL
                ) STRICT;
                PRAGMA user_version = 13;",
            )?;
            change.commit()?;
        }
        if version < 14 {
            let change = connection.transaction()?;
            // `step` est le moment du dernier code accepté : il ne sert pas deux fois.
            change.execute_batch(
                "CREATE TABLE second_factor (
                    account INTEGER PRIMARY KEY REFERENCES account (id) ON DELETE CASCADE,
                    secret BLOB NOT NULL,
                    step INTEGER NOT NULL
                ) STRICT;
                ALTER TABLE session ADD COLUMN verified INTEGER NOT NULL DEFAULT 0;
                CREATE TABLE tunnel (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    hostname TEXT NOT NULL,
                    account TEXT NOT NULL,
                    tunnel TEXT NOT NULL,
                    secret TEXT NOT NULL
                ) STRICT;
                PRAGMA user_version = 14;",
            )?;
            change.commit()?;
        }
        if version < 15 {
            let change = connection.transaction()?;
            // Le jeton est absent quand le service n'en veut plus.
            change.execute_batch(
                "CREATE TABLE online_account (
                    extension TEXT PRIMARY KEY,
                    issuer TEXT NOT NULL,
                    refresh TEXT
                ) STRICT;
                PRAGMA user_version = 15;",
            )?;
            change.commit()?;
        }
        if version < 16 {
            // Aucune table ne change, mais un plan peut contenir le contour d'une pièce : une version
            // d'avant la lirait comme un rectangle, et refuserait le plan. Elle doit refuser le fichier,
            // pour que le retour en arrière rende la copie faite avant la mise à jour.
            connection.pragma_update(None, "user_version", 16)?;
        }
        if version < 17 {
            let change = connection.transaction()?;
            change.execute_batch(
                "CREATE TABLE hidden_device (
                    device TEXT PRIMARY KEY
                ) STRICT, WITHOUT ROWID;
                CREATE TABLE hidden_detail (
                    device TEXT PRIMARY KEY,
                    details TEXT NOT NULL
                ) STRICT, WITHOUT ROWID;
                PRAGMA user_version = 17;",
            )?;
            change.commit()?;
        }
        Ok(Self(Mutex::new(connection)))
    }

    /// Relit tout le fichier : ses pages, ses liens, ses tables et son plan.
    pub(crate) fn check(&self) -> Result<(), StoreError> {
        {
            let connection = self.connection();
            let state: String = connection.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
            if state != "ok" {
                return Err(StoreError::Unexpected("pages abîmées"));
            }
            if connection.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err(StoreError::Unexpected("liens rompus"));
            }
            // Ni table absente, ni déclencheur ajouté par quelqu'un d'autre.
            let model = Self::prepare(Path::new(":memory:"))?;
            if shape(&connection)? != shape(&model.connection())? {
                return Err(StoreError::Unexpected("tables différentes"));
            }
        }
        self.plan()?;
        Ok(())
    }

    /// Le plan enregistré et son numéro de version.
    pub(crate) fn plan(&self) -> Result<Option<(u32, Plan)>, StoreError> {
        let row: Option<(u32, String)> = self
            .connection()
            .query_row("SELECT revision, data FROM plan", [], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        row.map(|(revision, data)| Ok((revision, serde_json::from_str(&data)?))).transpose()
    }

    /// Remplace le plan enregistré.
    pub(crate) async fn save_plan(self: &Arc<Self>, revision: u32, plan: &Plan) -> Result<(), StoreError> {
        let data = serde_json::to_string(plan)?;
        self.run(move |connection| {
            connection
                .execute("INSERT OR REPLACE INTO plan (id, revision, data) VALUES (1, ?1, ?2)", (revision, data))?;
            Ok(())
        })
        .await
    }

    /// Le thème enregistré, ou celui d'origine.
    pub(crate) fn theme(&self) -> Result<Theme, StoreError> {
        let connection = self.connection();
        let data: Option<String> = connection.query_row("SELECT data FROM theme", [], |row| row.get(0)).optional()?;
        // Un thème illisible ne doit pas empêcher la maison de démarrer.
        let known = data.and_then(|data| {
            serde_json::from_str(&data).inspect_err(|error| tracing::error!(%error, "thème illisible, ignoré")).ok()
        });
        Ok(known.unwrap_or_default())
    }

    pub(crate) async fn save_theme(self: &Arc<Self>, theme: Theme) -> Result<(), StoreError> {
        let data = serde_json::to_string(&theme)?;
        self.run(move |connection| {
            connection.execute("INSERT OR REPLACE INTO theme (id, data) VALUES (1, ?1)", [data])?;
            Ok(())
        })
        .await
    }

    /// Les appareils que personne ne veut voir, même absents de la maison en ce moment.
    pub(crate) fn hidden(&self) -> Result<BTreeSet<DeviceId>, StoreError> {
        let connection = self.connection();
        let mut query = connection.prepare("SELECT device FROM hidden_device")?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        // Un identifiant illisible ne désigne aucun appareil : rien n'est à masquer.
        Ok(rows.collect::<Result<Vec<_>, _>>()?.into_iter().filter_map(|id| DeviceId::new(id).ok()).collect())
    }

    pub(crate) async fn save_hidden(self: &Arc<Self>, devices: Vec<DeviceId>, hidden: bool) -> Result<(), StoreError> {
        self.run(move |connection| {
            let change = connection.transaction()?;
            {
                let mut query = change.prepare(if hidden {
                    "INSERT OR IGNORE INTO hidden_device (device) VALUES (?1)"
                } else {
                    "DELETE FROM hidden_device WHERE device = ?1"
                })?;
                for device in &devices {
                    query.execute([device.as_str()])?;
                }
            }
            change.commit()?;
            Ok(())
        })
        .await
    }

    /// Les informations que personne ne veut voir, par appareil.
    pub(crate) fn concealed(&self) -> Result<BTreeMap<DeviceId, Details>, StoreError> {
        let connection = self.connection();
        let mut query = connection.prepare("SELECT device, details FROM hidden_detail")?;
        let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        // Un choix illisible ne doit pas empêcher la maison de démarrer : tout se montre.
        let known = |(device, details): (String, String)| {
            Some((DeviceId::new(device).ok()?, serde_json::from_str(&details).ok()?))
        };
        Ok(rows.collect::<Result<Vec<_>, _>>()?.into_iter().filter_map(known).collect())
    }

    pub(crate) async fn save_concealed(
        self: &Arc<Self>,
        device: DeviceId,
        details: &Details,
    ) -> Result<(), StoreError> {
        let data = if details.is_empty() { None } else { Some(serde_json::to_string(details)?) };
        self.run(move |connection| {
            let device = device.as_str();
            match data {
                Some(data) => connection.execute(
                    "INSERT OR REPLACE INTO hidden_detail (device, details) VALUES (?1, ?2)",
                    [device, &data],
                )?,
                None => connection.execute("DELETE FROM hidden_detail WHERE device = ?1", [device])?,
            };
            Ok(())
        })
        .await
    }

    /// Exécute une opération sans bloquer le serveur pendant l'accès au disque.
    pub(crate) async fn run<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        let store = Arc::clone(self);
        let task = tokio::task::spawn_blocking(move || work(&mut store.connection()));
        task.await.unwrap_or(Err(StoreError::Interrupted))
    }

    pub(crate) fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Tout ce que contient un fichier : tables et colonnes, index, déclencheurs, vues.
fn shape(connection: &Connection) -> Result<Vec<(String, String, Option<String>)>, StoreError> {
    let mut query = connection.prepare(
        "SELECT item.type, item.name, part.name FROM sqlite_schema AS item
         LEFT JOIN pragma_table_info(item.name) AS part ORDER BY 1, 2, part.cid",
    )?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Ouvre un fichier que seul son propriétaire peut lire, en le créant au besoin.
pub fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Une sauvegarde créée avant les comptes était lisible par tous.
        if file.metadata()?.permissions().mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_file_is_left_alone() {
        let path = std::env::temp_dir().join(format!("genkano-{}-newer.db", std::process::id()));
        Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
        assert!(matches!(Store::open(&path), Err(StoreError::Newer(99))));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn measures_taken_before_energy_are_counted() {
        let path = std::env::temp_dir().join(format!("genkano-{}-energy.db", std::process::id()));
        Store::open(&path)
            .unwrap()
            .connection()
            .execute_batch(
                "DROP TABLE energy;
                DROP TABLE esphome;
                DROP TABLE peer;
                DROP TABLE identity;
                DROP TABLE second_factor;
                DROP TABLE tunnel;
                DROP TABLE online_account;
                DROP TABLE hidden_device;
                DROP TABLE hidden_detail;
                ALTER TABLE session DROP COLUMN verified;
                INSERT INTO series VALUES (1, 'prise', 'consumption'), (2, 'climat', 'temperature');
                INSERT INTO measure VALUES (7200, 1, 0, 9, 5), (7500, 1, 0, 9, 7), (10800, 1, 0, 9, 1), (7200, 2, 0, 9, 200);
                PRAGMA user_version = 10;",
            )
            .unwrap();
        let store = Store::open(&path).unwrap();
        let connection = store.connection();
        let mut query = connection.prepare("SELECT series, at_s, joules FROM energy").unwrap();
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
        let rows: Vec<(i64, i64, i64)> = rows.map(Result::unwrap).collect();
        assert_eq!(rows, [(1, 7200, 3600), (1, 10800, 300)]);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_theme_survives_and_a_broken_one_is_ignored() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        assert_eq!(store.theme().unwrap(), Theme::default());
        let round = Theme { corners: genkano_model::Corners::Round, ..Theme::default() };
        store.save_theme(round).await.unwrap();
        assert_eq!(store.theme().unwrap(), round);
        store.connection().execute("UPDATE theme SET data = '{}'", []).unwrap();
        assert_eq!(store.theme().unwrap(), Theme::default());
    }
}
