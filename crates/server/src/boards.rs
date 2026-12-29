//! Les tableaux de bord : des cartes choisies et rangées par une personne.

use std::sync::Arc;

use rusty_home_automation::SceneId;
use rusty_home_extension::{CardId, ExtensionId};
use rusty_home_model::{Capability, DeviceId, FloorId, RoomId};
use serde::{Deserialize, Serialize};

use crate::history::{Period, recorded};
use crate::store::{Store, StoreError};

const MAX_NAME: usize = 100;
const MAX_CARDS: usize = 60;
/// Tableaux d'une personne, et tableaux partagés.
const MAX_BOARDS: i64 = 30;

/// Une carte d'un tableau. Ce qu'elle montre peut avoir disparu depuis :
/// l'interface le dit, et le tableau garde sa place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "card", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Card {
    Device {
        device: DeviceId,
        /// Tous les réglages, ou seulement l'état et l'interrupteur.
        #[serde(default)]
        full: bool,
    },
    /// La lumière et le climat d'une pièce.
    Room {
        room: RoomId,
    },
    Scene {
        scene: SceneId,
    },
    Curve {
        device: DeviceId,
        capability: Capability,
        period: Period,
    },
    Floor {
        floor: FloorId,
    },
    /// Une carte dessinée d'après une extension.
    Extension {
        extension: ExtensionId,
        id: CardId,
    },
}

/// Un tableau valide : un nom, et des cartes en nombre raisonnable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawBoard")]
pub(crate) struct Board {
    name: String,
    cards: Vec<Card>,
}

#[derive(Deserialize)]
struct RawBoard {
    name: String,
    cards: Vec<Card>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum InvalidBoard {
    #[error("choisis un nom de 1 à {MAX_NAME} caractères")]
    Name,
    #[error("un tableau a {MAX_CARDS} cartes au plus")]
    TooLong,
    #[error("cette valeur n'a pas de courbe")]
    NoCurve,
}

impl TryFrom<RawBoard> for Board {
    type Error = InvalidBoard;

    fn try_from(RawBoard { name, cards }: RawBoard) -> Result<Self, InvalidBoard> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME {
            return Err(InvalidBoard::Name);
        }
        if cards.len() > MAX_CARDS {
            return Err(InvalidBoard::TooLong);
        }
        if cards.iter().any(|card| matches!(card, Card::Curve { capability, .. } if recorded(*capability).is_none())) {
            return Err(InvalidBoard::NoCurve);
        }
        Ok(Self { name: name.to_owned(), cards })
    }
}

/// Un tableau et qui le voit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Shown {
    /// Toute la maison le voit, et un administrateur le modifie. Sinon, il
    /// n'existe que pour la personne qui l'a composé.
    pub(crate) shared: bool,
    #[serde(flatten)]
    pub(crate) board: Board,
}

/// La personne qui demande. Une maison sans compte n'a que des tableaux partagés.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asker {
    pub(crate) account: Option<i64>,
    pub(crate) admin: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BoardRefused {
    /// Aussi pour le tableau d'une autre personne : son existence reste privée.
    #[error("Ce tableau n'existe plus.")]
    Unknown,
    #[error("Seul un administrateur change les tableaux de toute la maison.")]
    Reserved,
    #[error("Il y a déjà {MAX_BOARDS} tableaux. Supprimes-en un d'abord.")]
    TooMany,
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

impl Asker {
    /// Le propriétaire à écrire dans la sauvegarde : personne pour un tableau partagé.
    fn owner(self, shared: bool) -> Result<Option<i64>, BoardRefused> {
        match self.account {
            Some(account) if !shared => Ok(Some(account)),
            _ if self.admin => Ok(None),
            _ => Err(BoardRefused::Reserved),
        }
    }
}

impl Store {
    /// Les tableaux que cette personne voit, les partagés d'abord.
    pub(crate) async fn boards(self: &Arc<Self>, asker: Asker) -> Result<Vec<(i64, Shown)>, StoreError> {
        self.run(move |connection| {
            let mut rows = connection.prepare(
                "SELECT id, owner IS NULL, definition FROM board
                 WHERE owner IS NULL OR owner = ?1 ORDER BY owner IS NOT NULL, id",
            )?;
            let rows = rows.query_map([asker.account], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            let mut boards = Vec::new();
            for row in rows {
                let (id, shared, definition): (i64, bool, String) = row?;
                match serde_json::from_str(&definition) {
                    Ok(board) => boards.push((id, Shown { shared, board })),
                    Err(error) => tracing::error!(id, %error, "tableau illisible, ignoré"),
                }
            }
            Ok(boards)
        })
        .await
    }

    pub(crate) async fn add_board(self: &Arc<Self>, asker: Asker, shown: Shown) -> Result<i64, BoardRefused> {
        let owner = asker.owner(shown.shared)?;
        let definition = serde_json::to_string(&shown.board).map_err(StoreError::from)?;
        let added = self.run(move |connection| {
            let added = connection.execute(
                "INSERT INTO board (owner, definition)
                 SELECT ?1, ?2 WHERE (SELECT COUNT(*) FROM board WHERE owner IS ?1) < ?3",
                (owner, definition, MAX_BOARDS),
            )?;
            Ok((added > 0).then(|| connection.last_insert_rowid()))
        });
        added.await?.ok_or(BoardRefused::TooMany)
    }

    /// Remplace un tableau. Le partager le donne à toute la maison.
    pub(crate) async fn change_board(
        self: &Arc<Self>,
        asker: Asker,
        id: i64,
        shown: Shown,
    ) -> Result<(), BoardRefused> {
        self.check_board(asker, id).await?;
        let owner = asker.owner(shown.shared)?;
        let definition = serde_json::to_string(&shown.board).map_err(StoreError::from)?;
        let change = self.run(move |connection| {
            let query = "UPDATE board SET owner = ?2, definition = ?3 WHERE id = ?1";
            Ok(connection.execute(query, (id, owner, definition))?)
        });
        if change.await? > 0 { Ok(()) } else { Err(BoardRefused::Unknown) }
    }

    pub(crate) async fn remove_board(self: &Arc<Self>, asker: Asker, id: i64) -> Result<(), BoardRefused> {
        self.check_board(asker, id).await?;
        self.run(move |connection| Ok(connection.execute("DELETE FROM board WHERE id = ?1", [id])?)).await?;
        Ok(())
    }

    /// Vérifie que cette personne peut changer ce tableau.
    async fn check_board(self: &Arc<Self>, asker: Asker, id: i64) -> Result<(), BoardRefused> {
        use rusqlite::OptionalExtension;
        let query = "SELECT owner FROM board WHERE id = ?1";
        let owner: Option<Option<i64>> =
            self.run(move |connection| Ok(connection.query_row(query, [id], |row| row.get(0)).optional()?)).await?;
        match owner {
            Some(None) if asker.admin => Ok(()),
            Some(None) => Err(BoardRefused::Reserved),
            Some(owner) if owner == asker.account => Ok(()),
            _ => Err(BoardRefused::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_checked() {
        let read = |cards: &str| serde_json::from_str::<Board>(&format!(r#"{{"name":" Matin ","cards":[{cards}]}}"#));
        let board = read(r#"{"card":"device","device":"a"},{"card":"scene","scene":3}"#).unwrap();
        assert_eq!(board.name, "Matin");
        assert_eq!(board.cards.len(), 2);
        assert!(read(r#"{"card":"curve","device":"a","capability":"temperature","period":"week"}"#).is_ok());
        assert!(read(r#"{"card":"curve","device":"a","capability":"lock","period":"week"}"#).is_err());
        assert!(read(r#"{"card":"weather"}"#).is_err());
        assert!(read(&vec![r#"{"card":"room","room":"a"}"#; MAX_CARDS + 1].join(",")).is_err());
        assert!(serde_json::from_str::<Board>(r#"{"name":" ","cards":[]}"#).is_err());
    }

    #[tokio::test]
    async fn a_house_keeps_a_limited_number_of_boards() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let everyone = Asker { account: None, admin: true };
        let shown = Shown { shared: true, board: Board { name: "a".into(), cards: Vec::new() } };
        for _ in 0..MAX_BOARDS {
            store.add_board(everyone, shown.clone()).await.unwrap();
        }
        assert!(matches!(store.add_board(everyone, shown).await, Err(BoardRefused::TooMany)));
        assert_eq!(store.boards(everyone).await.unwrap().len(), 30);
    }
}
