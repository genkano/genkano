//! Comprend matterjs-server, le serveur Matter de l'Open Home Foundation.
//!
//! [`Controller`] lit ses messages et prépare ceux qu'il attend, sans toucher au
//! réseau. L'extension `extensions/matter` le relie à la maison.

mod buttons;
mod controller;
mod network;
mod units;

pub use controller::{Controller, Output};
