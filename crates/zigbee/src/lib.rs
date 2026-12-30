//! Appareils Zigbee de Rusty Home, reliés par Zigbee2MQTT.
//!
//! [`Bridge`] lit les messages de Zigbee2MQTT et dit quoi en faire, sans toucher
//! au réseau. L'extension `extensions/zigbee` le relie à la maison.
//!
//! Zigbee2MQTT doit publier ses messages en JSON, son réglage par défaut.

mod bridge;
mod exposes;
mod health;
mod network;

pub use bridge::{Bridge, Output};
