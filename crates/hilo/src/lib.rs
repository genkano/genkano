//! Suit et commande les appareils d'un compte Hilo, sans réseau ni horloge.
//!
//! Hilo n'a pas d'interface publique : celle-ci est celle de son application, décrite
//! par les projets libres `python-hilo` (Home Assistant) et `homebridge-hilo`. Le
//! service a trois parties. Une connexion ouverte (`hub`) donne la liste des
//! appareils, leur nom et leurs changements. Une question (`twin`) donne toutes les
//! valeurs d'un coup. Une demande par appareil le commande.

mod controller;
mod device;
mod hub;
mod twin;

pub use controller::{Call, Controller, Link, Lost, Method, Output, Reply, Request};

/// L'adresse qui donne le logement, ouvre la connexion et reçoit les commandes.
pub const API: &str = "https://api.hiloenergie.com";
/// L'adresse qui donne les valeurs.
pub const PLATFORM: &str = "https://platform.hiloenergie.com";
