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

pub use bridge::Update;
pub use client::{Closed, Config, Credentials, Zigbee, connect};
pub use health::Health;
pub use network::{Network, Node, Progress, Request, RequestError};
