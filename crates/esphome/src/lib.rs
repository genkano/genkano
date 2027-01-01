//! Les appareils ESPHome et leur API native, sans toucher au réseau.
//!
//! L'hôte ouvre la connexion et la garde ([`session`]). Le [`Controller`] lit
//! les messages : ce que l'appareil sait faire, ses valeurs, et ce qu'un écran
//! prévu pour Home Assistant demande à la maison ([`calls`]).

pub mod bluetooth;
mod calls;
mod controller;
mod entity;
mod protocol;
pub mod session;

pub use controller::{Controller, House, Output};
pub use genkano_link::wire;
