//! Appareils Zigbee de Rusty Home, reliés par Zigbee2MQTT.
//!
//! [`connect`] ouvre la connexion au courtier MQTT et rend de quoi envoyer des
//! commandes et recevoir les changements. La connexion se rétablit seule.
//!
//! Zigbee2MQTT doit publier ses messages en JSON, son réglage par défaut.

mod bridge;
mod client;
mod exposes;
mod health;
mod network;

pub use client::{Config, Credentials, Zigbee, connect};
pub use network::{Network, Request};

/// Un changement venu de Zigbee2MQTT.
pub type Update = rusty_home_link::Update<Network>;
