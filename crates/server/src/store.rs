//! La sauvegarde sur disque, dans un fichier SQLite.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, ErrorCode, OptionalExtension};
use rusty_home_model::Plan;
use thiserror::Error;

const VERSION: i64 = 6;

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
    /// Le fichier vient d'une version plus récente de Rusty Home.
    #[error("la sauvegarde vient d'une version plus récente de Rusty Home (format {0})")]
    Newer(i64),
    /// Le fichier ne peut pas être créé.
    #[error("fichier de sauvegarde : {0}")]
    File(#[from] std::io::Error),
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
        Ok(Self(Mutex::new(connection)))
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
        let path = std::env::temp_dir().join(format!("rusty-home-{}-newer.db", std::process::id()));
        Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
        assert!(matches!(Store::open(&path), Err(StoreError::Newer(99))));
        std::fs::remove_file(path).unwrap();
    }
}
