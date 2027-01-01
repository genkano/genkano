//! Relie et commande une Apple TV, comme le fait la télécommande d'un iPhone.
//!
//! L'Apple TV affiche un code une seule fois. Chacun retient ensuite la clé
//! publique de l'autre, et la prouve à chaque connexion. Rien ici ne touche au
//! réseau : l'extension transmet, le contrôleur comprend.

mod controller;
mod crypto;
mod frame;
mod message;
mod opack;
mod pairing;
#[cfg(any(test, feature = "simulated"))]
pub mod simulated;
mod srp;
mod tlv;

pub use controller::Controller;
