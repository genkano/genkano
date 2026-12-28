//! Moteur d'automatisations de Rusty Home.
//!
//! Le moteur ne lit pas l'horloge et n'envoie rien lui-même : il reçoit l'heure
//! et les changements de la maison, et rend les commandes à envoyer. Chaque cas
//! se teste ainsi sans attendre.

mod definition;
mod engine;

pub use definition::{Action, Automation, Condition, Invalid, Mode, Seconds, Test, Trigger};
pub use engine::{AutomationId, Effect, Engine, House, Skip};
