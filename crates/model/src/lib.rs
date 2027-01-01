//! Modèle de données de Genkano.
//!
//! Une valeur qui existe est valide : les constructeurs et la désérialisation
//! refusent un pourcentage de 140 ou deux pièces qui se chevauchent.

mod color;
mod command;
mod device;
mod event;
mod home;
mod id;
mod outline;
mod plan;
mod state;
mod theme;
mod value;

pub use color::Color;
pub use command::{Command, CommandRecord, CommandStatus, InvalidTransition, VacuumOrder};
pub use device::{Device, InvalidThermostat, Placement, Thermostat};
pub use event::{Event, EventKind};
pub use home::{Home, HomeError, Plan};
pub use id::{CommandId, DeviceId, EmptyId, FloorId, RoomId};
pub use outline::{Outline, OutlineError};
pub use plan::{Floor, PlanError, Position, Rect, Room};
pub use state::{Capability, DeviceStates, HeatingMode, State, UnsupportedCapability, Vacuum};
pub use theme::{Corners, Theme};
pub use value::{Celsius, Hue, LightHue, Lux, Mired, OutOfRange, Percent, Watts};
