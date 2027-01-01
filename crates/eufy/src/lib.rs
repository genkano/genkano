//! Suit les aspirateurs d'un compte eufy, sans réseau ni horloge.
//!
//! eufy ne décrit pas son service : l'interface est celle de son application, d'après
//! les projets libres `homebridge-eufy-robovac-matter` (essayé avec un X10 Pro Omni),
//! `eufy-clean` et `eufy-sdk`. Un aspirateur écoute et répond par un courtier MQTT, que
//! le compte joint avec un certificat donné par eufy.

mod account;
mod controller;
mod driver;
mod map;
mod robot;

use account::{Account, Broker, Login, Step};
use controller::{Call, Controller};
pub use controller::{Link, Output, Panel, Touch};
pub use driver::{Action, Door, Driver};
pub use map::Room;
pub use robot::Water;

/// Les adresses du service : la connexion, le compte, puis les aspirateurs.
pub const ADDRESSES: [&str; 3] =
    ["https://home-api.eufylife.com", "https://api.eufylife.com", "https://aiot-clean-api-pr.eufylife.com"];

/// Une demande au service.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// L'adresse complète.
    pub url: String,
    /// Les en-têtes.
    pub headers: Vec<(&'static str, String)>,
    /// Le contenu, en JSON. Sans lui, c'est une lecture.
    pub body: Option<Vec<u8>>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Le reste porte un mot de passe ou un jeton.
        f.debug_struct("Request").field("url", &self.url).finish_non_exhaustive()
    }
}

/// Une réponse du service.
#[derive(Clone, PartialEq, Eq)]
pub struct Reply {
    /// Son statut.
    pub status: u16,
    /// Son contenu.
    pub body: Vec<u8>,
}

/// Aucune réponse n'est arrivée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lost;
