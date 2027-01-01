use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{FloorId, Outline, RoomId};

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

/// Une pièce : un rectangle, ou un contour libre dans ce rectangle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// Identifiant de la pièce.
    pub id: RoomId,
    /// Nom affiché.
    pub name: String,
    /// Place de la pièce sur l'étage. Avec un contour, le rectangle qui l'entoure au plus juste.
    pub area: Rect,
    /// Le contour d'une pièce qui n'est pas un rectangle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
}

impl Room {
    /// Une pièce rectangulaire.
    pub fn new(id: RoomId, name: impl Into<String>, area: Rect) -> Self {
        Self { id, name: name.into(), area, outline: None }
    }

    /// Indique si le point est dans la pièce, murs compris.
    pub fn contains(&self, point: Position) -> bool {
        self.area.contains(point) && self.outline.as_ref().is_none_or(|outline| outline.contains(point))
    }

    /// Indique si deux pièces partagent une surface. Un mur mitoyen n'en est pas une.
    pub fn overlaps(&self, other: &Self) -> bool {
        if !self.area.overlaps(other.area) {
            return false;
        }
        match (&self.outline, &other.outline) {
            (None, None) => true,
            (Some(own), None) => own.overlaps(&other.area.into()),
            (None, Some(outline)) => outline.overlaps(&self.area.into()),
            (Some(own), Some(outline)) => own.overlaps(outline),
        }
    }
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
    /// Le contour n'occupe pas exactement le rectangle annoncé.
    #[error("le contour de la pièce {0} ne correspond pas à sa place")]
    Mismatch(RoomId),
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
    /// Le double de la plus petite surface : un triangle de deux côtés de [`Self::MIN_SIDE`].
    const MIN_DOUBLE_SURFACE: u128 = Self::MIN_SIDE as u128 * Self::MIN_SIDE as u128;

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
        if let Some(outline) = &room.outline {
            if outline.bounds() != area {
                return Err(PlanError::Mismatch(room.id));
            }
            if outline.double_surface() < Self::MIN_DOUBLE_SURFACE {
                return Err(PlanError::TooSmall(room.id));
            }
        }
        if let Some(other) = self.rooms.iter().find(|other| other.overlaps(&room)) {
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
        Room::new(RoomId::new(id).unwrap(), id, Rect { x, y, width, length })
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

    fn shaped(id: &str, corners: &[(u32, u32)]) -> Room {
        let corners = corners.iter().map(|&(x, y)| Position { x, y }).collect::<Vec<_>>();
        let outline = Outline::try_from(corners).unwrap();
        Room { outline: Some(outline.clone()), ..Room::new(RoomId::new(id).unwrap(), id, outline.bounds()) }
    }

    /// Un L de 400 sur 400, sans son quart en haut à droite.
    const L: [(u32, u32); 6] = [(0, 0), (200, 0), (200, 200), (400, 200), (400, 400), (0, 400)];

    #[test]
    fn a_room_fits_in_the_corner_of_another() {
        let mut floor = floor();
        floor.add_room(shaped("salon", &L)).unwrap();
        floor.add_room(room("bureau", 200, 0, 200, 200)).unwrap();
        assert!(matches!(floor.add_room(room("cellier", 199, 0, 100, 100)), Err(PlanError::Overlap(..))));
        assert!(!floor.rooms()[0].contains(Position { x: 300, y: 100 }));
        assert!(floor.rooms()[0].contains(Position { x: 300, y: 200 }));
    }

    #[test]
    fn slanted_walls_may_be_shared() {
        let mut floor = floor();
        floor.add_room(shaped("a", &[(0, 0), (400, 0), (0, 400)])).unwrap();
        floor.add_room(shaped("b", &[(400, 0), (400, 400), (0, 400)])).unwrap();
        assert_eq!(floor.rooms().len(), 2);
    }

    #[test]
    fn an_outline_must_match_its_area() {
        let wrong = Room { area: Rect { x: 0, y: 0, width: 500, length: 400 }, ..shaped("salon", &L) };
        assert!(matches!(floor().add_room(wrong), Err(PlanError::Mismatch(_))));
        let thin = shaped("fil", &[(0, 0), (400, 399), (400, 400)]);
        assert!(matches!(floor().add_room(thin), Err(PlanError::TooSmall(_))));
    }

    #[test]
    fn an_older_plan_stays_readable() {
        let json = r#"{"id":"a","name":"A","area":{"x":0,"y":0,"width":300,"length":300}}"#;
        let room: Room = serde_json::from_str(json).unwrap();
        assert_eq!(room.outline, None);
        assert_eq!(serde_json::to_string(&room).unwrap(), json);
    }
}
