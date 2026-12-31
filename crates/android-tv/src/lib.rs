//! Relie et commande un téléviseur Android TV ou Google TV, comme le fait la
//! télécommande sur téléphone.
//!
//! Le téléviseur affiche un code une seule fois. Il retient ensuite le certificat
//! que Genkano lui montre, et Genkano retient le sien. Rien ici ne touche au
//! réseau : l'extension transmet, le contrôleur comprend.

mod certificate;
mod controller;
mod frame;
mod pairing;
mod remote;

pub use controller::Controller;
pub use pairing::PORT as PAIRING_PORT;
pub use remote::PORT as REMOTE_PORT;
