//! Comprend les appareils Google Cast : Chromecast, téléviseurs et enceintes.
//!
//! Le volume et l'application en cours viennent de l'appareil lui-même. La
//! lecture vient de l'application, qui a sa propre adresse. Rien ici ne touche au
//! réseau : l'extension transmet, le contrôleur comprend.

mod controller;
mod frame;

pub use controller::{Controller, PORT};
