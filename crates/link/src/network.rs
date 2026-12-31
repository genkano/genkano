use genkano_model::DeviceId;

use crate::{Code, Node, ShownCode};

/// Le réseau d'une connexion : ses appareils physiques et son ouverture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Network {
    /// De nouveaux appareils peuvent entrer jusqu'à ce moment, en millisecondes
    /// depuis l'époque Unix.
    pub open_until_ms: Option<u64>,
    /// Le programme qui gère le réseau contrôle lui-même la présence des appareils.
    pub availability: bool,
    /// Le programme qui gère le réseau peut ajouter par Bluetooth un appareil
    /// tout neuf. Sinon, l'appareil doit déjà être sur le réseau de la maison.
    pub bluetooth: bool,
    /// Les appareils physiques, par adresse.
    pub nodes: Vec<Node>,
}

/// Une demande de changement du réseau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Ouvre le réseau aux nouveaux appareils pendant quelques minutes, ou le ferme.
    Open(bool),
    /// Ajoute un appareil avec son code d'association.
    Add(Code),
    /// Donne le code que l'appareil affiche, ou lui en demande un nouveau.
    Pair {
        /// L'adresse de l'appareil.
        address: String,
        /// Le code affiché, ou rien pour en afficher un nouveau.
        code: Option<ShownCode>,
    },
    /// Change le nom d'un appareil.
    Rename {
        /// L'adresse de l'appareil.
        address: String,
        /// Son nouveau nom.
        name: String,
    },
    /// Choisit l'appareil de la maison qui répond à un nom que l'appareil appelle.
    Link {
        /// L'adresse de l'appareil qui appelle.
        address: String,
        /// Le nom appelé.
        name: String,
        /// L'appareil qui répond, ou aucun.
        device: Option<DeviceId>,
    },
    /// Retire un appareil du réseau.
    Remove {
        /// L'adresse de l'appareil.
        address: String,
        /// L'oublie même s'il ne répond pas.
        force: bool,
    },
}
