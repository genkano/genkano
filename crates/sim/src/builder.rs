use std::collections::BTreeSet;
use std::error::Error;
use std::num::NonZeroU16;

use genkano_model::{
    Capability, Celsius, Color, Device, DeviceId, Floor, FloorId, HeatingMode, Home, Hue, Lux, Mired, OutOfRange,
    Percent, Placement, Position, Rect, Room, RoomId, State, Thermostat, Vacuum, Watts,
};

use crate::rng::Rng;

const FLOOR_WIDTH: u32 = 1000;
const FLOOR_LENGTH: u32 = 1400;

/// Identifiant et nom affiché.
type Label = (&'static str, &'static str);

/// Les pièces de chaque étage : bord gauche, bord haut, largeur et longueur.
/// Elles couvrent tout l'étage.
type RoomPlan = (Label, [u32; 4]);

const FLOORS: [(Label, [RoomPlan; 10]); 2] = [
    (
        ("rdc", "Rez-de-chaussée"),
        [
            (("cuisine", "Cuisine"), [0, 0, 400, 350]),
            (("salon", "Salon"), [400, 0, 600, 500]),
            (("salle-a-manger", "Salle à manger"), [0, 350, 400, 300]),
            (("entree", "Entrée"), [400, 500, 300, 400]),
            (("bureau", "Bureau"), [700, 500, 300, 400]),
            (("cellier", "Cellier"), [0, 650, 400, 150]),
            (("buanderie", "Buanderie"), [0, 800, 400, 150]),
            (("bibliotheque", "Bibliothèque"), [0, 950, 400, 450]),
            (("garage", "Garage"), [400, 900, 350, 500]),
            (("veranda", "Véranda"), [750, 900, 250, 500]),
        ],
    ),
    (
        ("etage", "Étage"),
        [
            (("chambre-1", "Chambre 1"), [0, 0, 500, 400]),
            (("chambre-2", "Chambre 2"), [500, 0, 500, 400]),
            (("salle-de-bain", "Salle de bain"), [0, 400, 300, 250]),
            (("palier", "Palier"), [300, 400, 400, 500]),
            (("dressing", "Dressing"), [700, 400, 300, 250]),
            (("salle-d-eau", "Salle d'eau"), [0, 650, 300, 250]),
            (("atelier", "Atelier"), [700, 650, 300, 250]),
            (("chambre-3", "Chambre 3"), [0, 900, 350, 500]),
            (("chambre-amis", "Chambre d'amis"), [350, 900, 300, 500]),
            (("salle-de-jeux", "Salle de jeux"), [650, 900, 350, 500]),
        ],
    ),
];

/// Identifiant, nom, place en pourcentage de la pièce et capacités.
type Furnishing = (&'static str, &'static str, u32, u32, &'static [Capability]);

/// Les appareils de chaque pièce, avec leur place en pourcentage de la pièce.
const DEVICES: [Furnishing; 10] = {
    use Capability::*;
    [
        ("plafonnier", "Plafonnier", 50, 45, &[Power, Brightness, ColorTemperature]),
        ("lampadaire", "Lampadaire", 85, 15, &[Power, Brightness, ColorTemperature]),
        ("bandeau", "Bandeau", 12, 60, &[Power, Brightness, ColorTemperature, Color]),
        ("prise", "Prise", 95, 75, &[Power, Consumption]),
        ("volet-gauche", "Volet gauche", 25, 2, &[CoverPosition, Battery]),
        ("volet-droit", "Volet droit", 75, 2, &[CoverPosition, Battery]),
        ("climat", "Capteur de climat", 5, 88, &[Temperature, Humidity, Battery]),
        ("presence", "Détecteur de présence", 95, 95, &[Occupancy, Battery]),
        ("fenetre", "Contact de fenêtre", 50, 2, &[Contact, Battery]),
        ("radiateur", "Radiateur", 5, 25, &[TargetTemperature, HeatingMode, Heating, Temperature, Battery]),
    ]
};

/// Les appareils d'une seule pièce : la pièce, puis l'appareil.
const EXTRAS: [(&str, Furnishing); 5] = {
    use Capability::*;
    [
        ("entree", ("serrure", "Serrure", 2, 50, &[Lock, LockJammed, Battery])),
        ("palier", ("fumee", "Détecteur de fumée", 50, 50, &[Smoke, CarbonMonoxide, Battery])),
        ("salle-de-bain", ("fuite", "Détecteur de fuite", 60, 80, &[WaterLeak, Battery])),
        ("cuisine", ("aspirateur", "Aspirateur", 70, 90, &[Vacuum, Battery])),
        ("salon", ("telecommande", "Télécommande", 60, 70, &[Battery])),
    ]
};

/// Ce que la télécommande annonce.
const ACTIONS: [&str; 4] = ["on", "off", "brightness_move_up", "brightness_move_down"];

pub(crate) fn build() -> Result<Home, Box<dyn Error>> {
    let mut home = Home::default();
    for ((floor_id, floor_name), rooms) in FLOORS {
        let mut floor = Floor::new(FloorId::new(floor_id)?, floor_name, FLOOR_WIDTH, FLOOR_LENGTH);
        for ((id, name), [x, y, width, length]) in rooms {
            let area = Rect { x, y, width, length };
            floor.add_room(Room::new(RoomId::new(id)?, name, area))?;
        }
        home.add_floor(floor)?;
    }

    let rooms: Vec<Room> = home.rooms().cloned().collect();
    for room in &rooms {
        for (id, name, dx, dy, capabilities) in DEVICES {
            home.add_device(device(room, id, name, dx, dy, capabilities)?)?;
        }
        for (_, (id, name, dx, dy, capabilities)) in EXTRAS.into_iter().filter(|extra| extra.0 == room.id.as_str()) {
            let mut device = device(room, id, name, dx, dy, capabilities)?;
            if id == "telecommande" {
                device.actions = ACTIONS.map(str::to_owned).into();
            }
            home.add_device(device)?;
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
    let modes = BTreeSet::from([HeatingMode::Off, HeatingMode::Auto, HeatingMode::Heat]);
    let step = NonZeroU16::new(5).ok_or("un pas nul")?;
    let thermostat = Thermostat::new(Celsius::new(50)?, Celsius::new(300)?, step, modes)?;
    Ok(Device {
        id: DeviceId::new(format!("{}.{id}", room.id))?,
        name: name.into(),
        placement: Some(Placement {
            room: room.id.clone(),
            position: Position {
                x: room.area.x + room.area.width * dx / 100,
                y: room.area.y + room.area.length * dy / 100,
            },
        }),
        capabilities: capabilities.iter().copied().collect(),
        thermostat: capabilities.contains(&Capability::TargetTemperature).then_some(thermostat),
        actions: BTreeSet::new(),
    })
}

pub(crate) fn initial_state(capability: Capability, rng: &mut Rng) -> Result<State, OutOfRange> {
    Ok(match capability {
        Capability::Power => State::Power(rng.below(5) == 0),
        Capability::Brightness => State::Brightness(Percent::try_from(rng.between(20, 100))?),
        Capability::ColorTemperature => State::ColorTemperature(Mired::try_from(rng.between(200, 450))?),
        Capability::Color => State::Color(Color { hue: Hue::try_from(rng.between(0, 359))?, saturation: Percent::MAX }),
        Capability::CoverPosition => State::CoverPosition(Percent::try_from(rng.between(0, 100))?),
        Capability::TargetTemperature => State::TargetTemperature(Celsius::new(200)?),
        Capability::HeatingMode => State::HeatingMode(HeatingMode::Heat),
        Capability::Lock => State::Lock(true),
        Capability::Playing => State::Playing(false),
        Capability::Volume => State::Volume(Percent::try_from(rng.between(10, 50))?),
        Capability::Vacuum => State::Vacuum(Vacuum::Docked),
        // Corrigé dès que la consigne et la température sont connues.
        Capability::Heating => State::Heating(false),
        Capability::LockJammed => State::LockJammed(false),
        Capability::Smoke => State::Smoke(false),
        Capability::CarbonMonoxide => State::CarbonMonoxide(false),
        Capability::WaterLeak => State::WaterLeak(false),
        Capability::Illuminance => State::Illuminance(Lux::try_from(rng.between(0, 500))?),
        Capability::Temperature => State::Temperature(Celsius::try_from(rng.between(180, 230))?),
        Capability::Humidity => State::Humidity(Percent::try_from(rng.between(35, 60))?),
        Capability::Occupancy => State::Occupancy(rng.below(4) == 0),
        Capability::Contact => State::Contact(false),
        Capability::Consumption => State::Consumption(Watts::try_from(rng.between(0, 300))?),
        Capability::Battery => State::Battery(Percent::try_from(rng.between(40, 100))?),
    })
}
