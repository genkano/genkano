//! Moteur d'automatisations de Rusty Home.
//!
//! Le moteur ne lit pas l'horloge et n'envoie rien lui-même : il reçoit l'heure
//! et les changements de la maison, et rend les commandes à envoyer. Chaque cas
//! se teste ainsi sans attendre.

mod calendar;
mod definition;
mod engine;
mod pending;
mod pilot;
mod scene;
mod trace;
mod trial;

pub use calendar::{Calendar, Day, Days, Offset, Place, Sun, TimeOfDay};
pub use definition::{Action, Automation, Condition, Invalid, Mode, Seconds, Test, Trigger};
pub use engine::{AutomationId, Effect, Engine, House, Now, Skip};
pub use pending::Pending;
pub use pilot::{Known, News, Output, Pilot, Surroundings, Wish};
pub use scene::{Scene, SceneCommand, SceneId};
pub use trace::{Done, Origin, Outcome, Problem, Trace, Verdict};
pub use trial::{Trial, Unplayable};
