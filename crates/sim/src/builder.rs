use std::error::Error;

use rusty_home_model::{
    Capability, Celsius, Device, DeviceId, Floor, FloorId, Home, Mired, OutOfRange, Percent, Placement, Position, Rect,
    Room, RoomId, State, Watts,
};

use crate::rng::Rng;

const ROOM: u32 = 400;
const COLUMNS: u32 = 5;
/// Identifiant et nom affiché.
type Label = (&'static str, &'static str);

const FLOORS: [(Label, [Label; 10]); 2] = [
    (
        ("rdc", "Rez-de-chaussée"),
        [
            ("entree", "Entrée"),
            ("salon", "Salon"),
            ("salle-a-manger", "Salle à manger"),
            ("cuisine", "Cuisine"),
            ("cellier", "Cellier"),
            ("bureau", "Bureau"),
            ("bibliotheque", "Bibliothèque"),
            ("buanderie", "Buanderie"),
            ("garage", "Garage"),
            ("veranda", "Véranda"),
        ],
    ),
    (
        ("etage", "Étage"),
        [
            ("palier", "Palier"),
            ("chambre-1", "Chambre 1"),
            ("chambre-2", "Chambre 2"),
            ("chambre-3", "Chambre 3"),
            ("chambre-amis", "Chambre d'amis"),
            ("salle-de-bain", "Salle de bain"),
            ("salle-d-eau", "Salle d'eau"),
            ("dressing", "Dressing"),
            ("salle-de-jeux", "Salle de jeux"),
            ("atelier", "Atelier"),
        ],
    ),
];

/// Les appareils de chaque pièce, avec leur décalage dans la pièce.
const DEVICES: [(&str, &str, u32, u32, &[Capability]); 10] = {
    use Capability::*;
    [
        ("plafonnier", "Plafonnier", 200, 200, &[Power, Brightness, ColorTemperature]),
        ("lampadaire", "Lampadaire", 350, 50, &[Power, Brightness, ColorTemperature]),
        ("bandeau", "Bandeau", 50, 200, &[Power, Brightness, ColorTemperature]),
        ("prise", "Prise", 380, 300, &[Power, Consumption]),
        ("volet-gauche", "Volet gauche", 100, 10, &[CoverPosition, Battery]),
        ("volet-droit", "Volet droit", 300, 10, &[CoverPosition, Battery]),
        ("climat", "Capteur de climat", 20, 350, &[Temperature, Humidity, Battery]),
        ("presence", "Détecteur de présence", 380, 380, &[Occupancy, Battery]),
        ("fenetre", "Contact de fenêtre", 200, 10, &[Contact, Battery]),
        ("radiateur", "Radiateur", 20, 100, &[TargetTemperature, Temperature, Battery]),
    ]
};

pub(crate) fn build() -> Result<Home, Box<dyn Error>> {
    let mut home = Home::default();
    for ((floor_id, floor_name), rooms) in FLOORS {
        let mut floor = Floor::new(FloorId::new(floor_id)?, floor_name, COLUMNS * ROOM, 2 * ROOM);
        for (index, (id, name)) in (0..).zip(rooms) {
            let area = Rect { x: index % COLUMNS * ROOM, y: index / COLUMNS * ROOM, width: ROOM, length: ROOM };
            floor.add_room(Room { id: RoomId::new(id)?, name: name.into(), area })?;
        }
        home.add_floor(floor)?;
    }

    let rooms: Vec<Room> = home.rooms().cloned().collect();
    for room in &rooms {
        for (id, name, dx, dy, capabilities) in DEVICES {
            home.add_device(device(room, id, name, dx, dy, capabilities)?)?;
        }
        if room.id.as_str() == "entree" {
            let lock = [Capability::Lock, Capability::Battery];
            home.add_device(device(room, "serrure", "Serrure", 10, 200, &lock)?)?;
        }
    }
    Ok(home)
}

fn device(
    room: &Room,
    id: &str,
    name: &str,
    dx: u32,
    dy: u32,
    capabilities: &[Capability],
) -> Result<Device, Box<dyn Error>> {
    Ok(Device {
        id: DeviceId::new(format!("{}.{id}", room.id))?,
        name: name.into(),
        placement: Some(Placement {
            room: room.id.clone(),
            position: Position { x: room.area.x + dx, y: room.area.y + dy },
        }),
        capabilities: capabilities.iter().copied().collect(),
    })
}

pub(crate) fn initial_state(capability: Capability, rng: &mut Rng) -> Result<State, OutOfRange> {
    Ok(match capability {
        Capability::Power => State::Power(rng.below(3) == 0),
        Capability::Brightness => State::Brightness(Percent::try_from(rng.between(20, 100))?),
        Capability::ColorTemperature => State::ColorTemperature(Mired::try_from(rng.between(200, 450))?),
        Capability::CoverPosition => State::CoverPosition(Percent::try_from(rng.between(0, 100))?),
        Capability::TargetTemperature => State::TargetTemperature(Celsius::new(200)?),
        Capability::Lock => State::Lock(true),
        Capability::Temperature => State::Temperature(Celsius::try_from(rng.between(180, 230))?),
        Capability::Humidity => State::Humidity(Percent::try_from(rng.between(35, 60))?),
        Capability::Occupancy => State::Occupancy(rng.below(4) == 0),
        Capability::Contact => State::Contact(false),
        Capability::Consumption => State::Consumption(Watts::try_from(rng.between(0, 300))?),
        Capability::Battery => State::Battery(Percent::try_from(rng.between(40, 100))?),
    })
}
