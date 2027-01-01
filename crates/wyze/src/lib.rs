//! Suit les prises et les caméras d'un compte Wyze, sans réseau ni horloge.
//!
//! Wyze donne une clé à chaque personne, mais ne décrit pas le reste : l'interface est
//! celle de son application et de sa page web, d'après les projets libres `wyzeapy`,
//! `wyze-sdk` et `wyze-api`. L'hôte écrit le jeton du compte et la signature là où les
//! demandes portent `{{access}}` et `{{signature}}`.

mod controller;
mod device;
mod signal;

pub use controller::{Call, Controller, IceServer, Link, Lost, Output, Reply, Request};
pub use signal::{Candidate, Signal};

/// L'adresse du service.
pub const API: &str = "https://app.wyzecam.com";
