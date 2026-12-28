//! La sauvegarde sur disque, dans un fichier SQLite.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension};
use rusty_home_model::Plan;
use thiserror::Error;

const VERSION: i64 = 1;

/// La sauvegarde ne peut pas être lue ou écrite.
#[derive(Debug, Error)]
pub enum StoreError {
    /// SQLite a refusé l'opération.
    #[error("sauvegarde : {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Le plan enregistré est illisible.
    #[error("plan enregistré illisible : {0}")]
    Plan(#[from] serde_json::Error),
    /// Le fichier vient d'une version plus récente de Rusty Home.
    #[error("la sauvegarde vient d'une version plus récente de Rusty Home (format {0})")]
    Newer(i64),
}

/// Le fichier de sauvegarde.
pub struct Store(Mutex<Connection>);

impl Store {
    /// Ouvre la sauvegarde, ou la crée.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut connection = Connection::open(path)?;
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
    pub(crate) fn save_plan(&self, revision: u32, plan: &Plan) -> Result<(), StoreError> {
        let data = serde_json::to_string(plan)?;
        self.connection()
            .execute("INSERT OR REPLACE INTO plan (id, revision, data) VALUES (1, ?1, ?2)", (revision, data))?;
        Ok(())
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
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
