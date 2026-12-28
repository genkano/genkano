use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Device, DeviceId, Floor, FloorId, Room, RoomId};

/// Un élément ne peut pas être ajouté à la maison.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HomeError {
    /// L'identifiant d'étage est déjà pris.
    #[error("l'étage {0} existe déjà")]
    DuplicateFloor(FloorId),
    /// L'identifiant de pièce est déjà pris, sur cet étage ou un autre.
    #[error("la pièce {0} existe déjà")]
    DuplicateRoom(RoomId),
    /// L'identifiant d'appareil est déjà pris.
    #[error("l'appareil {0} existe déjà")]
    DuplicateDevice(DeviceId),
    /// L'appareil est posé dans une pièce inconnue.
    #[error("l'appareil {device} est dans la pièce inconnue {room}")]
    UnknownRoom {
        /// L'appareil refusé.
        device: DeviceId,
        /// La pièce introuvable.
        room: RoomId,
    },
    /// La position de l'appareil est hors de sa pièce.
    #[error("l'appareil {device} est hors de la pièce {room}")]
    OutsideRoom {
        /// L'appareil refusé.
        device: DeviceId,
        /// La pièce annoncée.
        room: RoomId,
    },
}

/// La maison : ses étages et ses appareils.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawHome", into = "RawHome")]
pub struct Home {
    floors: Vec<Floor>,
    devices: BTreeMap<DeviceId, Device>,
}

#[derive(Serialize, Deserialize)]
struct RawHome {
    floors: Vec<Floor>,
    devices: Vec<Device>,
}

impl From<Home> for RawHome {
    fn from(home: Home) -> Self {
        Self { floors: home.floors, devices: home.devices.into_values().collect() }
    }
}

impl TryFrom<RawHome> for Home {
    type Error = HomeError;

    fn try_from(raw: RawHome) -> Result<Self, HomeError> {
        let mut home = Self::default();
        for floor in raw.floors {
            home.add_floor(floor)?;
        }
        for device in raw.devices {
            home.add_device(device)?;
        }
        Ok(home)
    }
}

impl Home {
    /// Les étages, dans l'ordre d'ajout.
    pub fn floors(&self) -> &[Floor] {
        &self.floors
    }

    /// Toutes les pièces, étage par étage.
    pub fn rooms(&self) -> impl Iterator<Item = &Room> {
        self.floors.iter().flat_map(Floor::rooms)
    }

    /// Les appareils, triés par identifiant.
    pub fn devices(&self) -> impl Iterator<Item = &Device> {
        self.devices.values()
    }

    /// Cherche un appareil.
    pub fn device(&self, id: &DeviceId) -> Option<&Device> {
        self.devices.get(id)
    }

    /// Ajoute un étage et ses pièces.
    pub fn add_floor(&mut self, floor: Floor) -> Result<(), HomeError> {
        if self.floors.iter().any(|other| other.id() == floor.id()) {
            return Err(HomeError::DuplicateFloor(floor.id().clone()));
        }
        if let Some(room) = floor.rooms().iter().find(|room| self.rooms().any(|other| other.id == room.id)) {
            return Err(HomeError::DuplicateRoom(room.id.clone()));
        }
        self.floors.push(floor);
        Ok(())
    }

    /// Ajoute un appareil. S'il est posé, sa position doit être dans sa pièce.
    pub fn add_device(&mut self, device: Device) -> Result<(), HomeError> {
        if self.devices.contains_key(&device.id) {
            return Err(HomeError::DuplicateDevice(device.id));
        }
        if let Some(placement) = &device.placement {
            let room = placement.room.clone();
            match self.rooms().find(|candidate| candidate.id == room) {
                None => return Err(HomeError::UnknownRoom { device: device.id, room }),
                Some(found) if !found.area.contains(placement.position) => {
                    return Err(HomeError::OutsideRoom { device: device.id, room });
                }
                Some(_) => {}
            }
        }
        self.devices.insert(device.id.clone(), device);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{Capability, Placement, Position, Rect};

    fn floor(id: &str, room: &str) -> Floor {
        let mut floor = Floor::new(FloorId::new(id).unwrap(), id, 1000, 1000);
        let area = Rect { x: 0, y: 0, width: 400, length: 300 };
        floor.add_room(Room { id: RoomId::new(room).unwrap(), name: room.into(), area }).unwrap();
        floor
    }

    fn lamp(id: &str, place: Option<(&str, u32, u32)>) -> Device {
        Device {
            id: DeviceId::new(id).unwrap(),
            name: id.into(),
            placement: place
                .map(|(room, x, y)| Placement { room: RoomId::new(room).unwrap(), position: Position { x, y } }),
            capabilities: BTreeSet::from([Capability::Power]),
        }
    }

    #[test]
    fn devices_must_be_inside_their_room() {
        let mut home = Home::default();
        home.add_floor(floor("rdc", "salon")).unwrap();
        home.add_device(lamp("a", Some(("salon", 200, 100)))).unwrap();
        home.add_device(lamp("b", None)).unwrap();
        assert!(matches!(home.add_device(lamp("a", None)), Err(HomeError::DuplicateDevice(_))));
        assert!(matches!(home.add_device(lamp("c", Some(("salon", 401, 0)))), Err(HomeError::OutsideRoom { .. })));
        assert!(matches!(home.add_device(lamp("c", Some(("cave", 0, 0)))), Err(HomeError::UnknownRoom { .. })));
        assert_eq!(home.devices().count(), 2);
    }

    #[test]
    fn room_ids_are_unique_across_floors() {
        let mut home = Home::default();
        home.add_floor(floor("rdc", "salon")).unwrap();
        assert!(matches!(home.add_floor(floor("etage", "salon")), Err(HomeError::DuplicateRoom(_))));
        assert!(matches!(home.add_floor(floor("rdc", "bureau")), Err(HomeError::DuplicateFloor(_))));
    }

    #[test]
    fn a_home_survives_a_json_round_trip() {
        let mut home = Home::default();
        home.add_floor(floor("rdc", "salon")).unwrap();
        home.add_device(lamp("a", Some(("salon", 200, 100)))).unwrap();
        let json = serde_json::to_string(&home).unwrap();
        assert_eq!(serde_json::from_str::<Home>(&json).unwrap(), home);
        assert!(serde_json::from_str::<Home>(&json.replace("\"x\":200", "\"x\":900")).is_err());
    }
}
