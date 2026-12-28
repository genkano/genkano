use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{FloorId, RoomId};

/// Un point du plan, en centimètres depuis le coin haut gauche de l'étage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    /// Distance depuis la gauche.
    pub x: u32,
    /// Distance depuis le haut.
    pub y: u32,
}

/// Un rectangle du plan, en centimètres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    /// Bord gauche.
    pub x: u32,
    /// Bord haut.
    pub y: u32,
    /// Largeur, de gauche à droite.
    pub width: u32,
    /// Longueur, de haut en bas.
    pub length: u32,
}

impl Rect {
    // En u64, une somme de deux u32 ne peut pas déborder.
    fn right(self) -> u64 {
        u64::from(self.x) + u64::from(self.width)
    }

    fn bottom(self) -> u64 {
        u64::from(self.y) + u64::from(self.length)
    }

    /// Indique si deux rectangles partagent une surface. Un mur mitoyen n'en est pas une.
    pub fn overlaps(self, other: Self) -> bool {
        u64::from(self.x) < other.right()
            && u64::from(other.x) < self.right()
            && u64::from(self.y) < other.bottom()
            && u64::from(other.y) < self.bottom()
    }

    /// Indique si le point est dans le rectangle, bords compris.
    pub fn contains(self, point: Position) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && u64::from(point.x) <= self.right()
            && u64::from(point.y) <= self.bottom()
    }

    /// Le centre du rectangle.
    pub fn center(self) -> Position {
        Position { x: self.x.saturating_add(self.width / 2), y: self.y.saturating_add(self.length / 2) }
    }
}

/// Une pièce rectangulaire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// Identifiant de la pièce.
    pub id: RoomId,
    /// Nom affiché.
    pub name: String,
    /// Place de la pièce sur l'étage.
    pub area: Rect,
}

/// Une pièce ne peut pas être posée sur le plan.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PlanError {
    /// Un côté est plus court que [`Floor::MIN_SIDE`].
    #[error("la pièce {0} est trop petite")]
    TooSmall(RoomId),
    /// La pièce sort de l'étage.
    #[error("la pièce {0} dépasse de l'étage")]
    OutsideFloor(RoomId),
    /// L'identifiant est déjà pris.
    #[error("la pièce {0} existe déjà")]
    DuplicateRoom(RoomId),
    /// Deux pièces se chevauchent.
    #[error("les pièces {0} et {1} se chevauchent")]
    Overlap(RoomId, RoomId),
}

/// Un étage et ses pièces, qui ne se chevauchent jamais.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFloor")]
pub struct Floor {
    id: FloorId,
    name: String,
    width: u32,
    length: u32,
    rooms: Vec<Room>,
}

#[derive(Deserialize)]
struct RawFloor {
    id: FloorId,
    name: String,
    width: u32,
    length: u32,
    rooms: Vec<Room>,
}

impl TryFrom<RawFloor> for Floor {
    type Error = PlanError;

    fn try_from(raw: RawFloor) -> Result<Self, PlanError> {
        let mut floor = Self::new(raw.id, raw.name, raw.width, raw.length);
        for room in raw.rooms {
            floor.add_room(room)?;
        }
        Ok(floor)
    }
}

impl Floor {
    /// Le plus petit côté d'une pièce, en centimètres.
    pub const MIN_SIDE: u32 = 50;

    /// Crée un étage vide, aux dimensions données en centimètres.
    pub fn new(id: FloorId, name: impl Into<String>, width: u32, length: u32) -> Self {
        Self { id, name: name.into(), width, length, rooms: Vec::new() }
    }

    /// Identifiant de l'étage.
    pub fn id(&self) -> &FloorId {
        &self.id
    }

    /// Nom affiché.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Les pièces, dans l'ordre d'ajout.
    pub fn rooms(&self) -> &[Room] {
        &self.rooms
    }

    /// Cherche une pièce.
    pub fn room(&self, id: &RoomId) -> Option<&Room> {
        self.rooms.iter().find(|room| room.id == *id)
    }

    /// Pose une pièce sur l'étage.
    pub fn add_room(&mut self, room: Room) -> Result<(), PlanError> {
        let area = room.area;
        if self.room(&room.id).is_some() {
            return Err(PlanError::DuplicateRoom(room.id));
        }
        if area.width < Self::MIN_SIDE || area.length < Self::MIN_SIDE {
            return Err(PlanError::TooSmall(room.id));
        }
        if area.right() > u64::from(self.width) || area.bottom() > u64::from(self.length) {
            return Err(PlanError::OutsideFloor(room.id));
        }
        if let Some(other) = self.rooms.iter().find(|other| other.area.overlaps(area)) {
            return Err(PlanError::Overlap(room.id, other.id.clone()));
        }
        self.rooms.push(room);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str, x: u32, y: u32, width: u32, length: u32) -> Room {
        Room { id: RoomId::new(id).unwrap(), name: id.into(), area: Rect { x, y, width, length } }
    }

    fn floor() -> Floor {
        Floor::new(FloorId::new("rdc").unwrap(), "Rez-de-chaussée", 1000, 1000)
    }

    #[test]
    fn neighbours_may_share_a_wall() {
        let mut floor = floor();
        floor.add_room(room("salon", 0, 0, 500, 400)).unwrap();
        floor.add_room(room("cuisine", 500, 0, 500, 400)).unwrap();
        assert_eq!(floor.rooms().len(), 2);
    }

    #[test]
    fn invalid_rooms_are_refused() {
        let mut floor = floor();
        floor.add_room(room("salon", 0, 0, 500, 400)).unwrap();
        assert!(matches!(floor.add_room(room("bureau", 499, 0, 100, 100)), Err(PlanError::Overlap(..))));
        assert!(matches!(floor.add_room(room("salon", 600, 0, 100, 100)), Err(PlanError::DuplicateRoom(_))));
        assert!(matches!(floor.add_room(room("bureau", 950, 0, 100, 100)), Err(PlanError::OutsideFloor(_))));
        assert!(matches!(floor.add_room(room("bureau", u32::MAX, 0, 100, 100)), Err(PlanError::OutsideFloor(_))));
        assert!(matches!(floor.add_room(room("bureau", 600, 0, 49, 100)), Err(PlanError::TooSmall(_))));
        assert_eq!(floor.rooms().len(), 1);
    }

    #[test]
    fn json_cannot_bypass_the_rules() {
        let json = r#"{"id":"rdc","name":"RDC","width":1000,"length":1000,"rooms":[
            {"id":"a","name":"A","area":{"x":0,"y":0,"width":300,"length":300}},
            {"id":"b","name":"B","area":{"x":200,"y":0,"width":300,"length":300}}]}"#;
        let error = serde_json::from_str::<Floor>(json).unwrap_err();
        assert!(error.to_string().contains("se chevauchent"));
    }
}
