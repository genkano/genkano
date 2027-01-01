//! Ce que partagent les connexions aux appareils, comme Zigbee et Matter.
//!
//! Une connexion annonce des [`Update`], décrit ses appareils physiques avec des
//! [`Node`] et suit ses commandes avec [`Commands`].

mod code;
mod commands;
mod controls;
pub mod local;
mod maps;
pub mod mqtt;
mod network;
mod node;
pub mod wire;

use std::collections::BTreeSet;
use std::fmt;

pub use code::{Code, ShownCode};
pub use commands::Commands;
pub use controls::{Adjustments, Choice, Control, InvalidControl, Panels, Range, Reading, Shape, Unsettable, settable};
use genkano_model::{Device, DeviceId, Event};
pub use maps::{InvalidMap, Map, Maps, Mark, Point, Sign, Zone};
pub use network::{Network, Request};
pub use node::{Call, Health, Node, Progress};

/// Un changement venu d'une connexion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// Les appareils sont joignables (`true`) ou non (`false`).
    Online(bool),
    /// La liste complète des appareils, à la connexion puis à chaque changement.
    Devices(Vec<Device>),
    /// Ceux de ces appareils qui sont des caméras, après chaque liste.
    Cameras(BTreeSet<DeviceId>),
    /// Les réglages que l'extension décrit, après chaque liste.
    Controls(Panels),
    /// La valeur d'un de ces réglages a changé.
    Reading {
        /// L'appareil réglé.
        device: DeviceId,
        /// L'identifiant du réglage dans cet appareil.
        control: String,
        /// Absente si elle n'est plus connue.
        value: Option<Reading>,
    },
    /// Les plans que l'extension dessine, après chaque liste.
    Maps(Maps),
    /// Les repères d'un de ces plans ont bougé.
    Marks {
        /// L'appareil du plan.
        device: DeviceId,
        /// Tous ses repères.
        marks: Vec<Mark>,
    },
    /// Le réseau, à la connexion puis à chaque changement.
    Network(Network),
    /// Un changement sur un appareil.
    Event(Event),
}

/// Une demande de changement du réseau n'a pas abouti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    /// Le programme qui gère le réseau n'est pas joignable.
    Offline,
    /// L'appareil n'est plus dans le réseau.
    UnknownNode,
    /// Ce nom n'est pas accepté.
    InvalidName,
    /// Un autre appareil porte ce nom.
    NameTaken,
    /// Ce n'est pas un code d'association.
    InvalidCode,
    /// Aucun appareil de la maison ne porte cet identifiant.
    UnknownDevice,
    /// La demande a été refusée.
    Refused,
    /// Aucune réponse n'est arrivée à temps.
    NoAnswer,
}

/// La connexion est arrêtée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

impl fmt::Display for Closed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("la connexion aux appareils est arrêtée")
    }
}

impl std::error::Error for Closed {}
