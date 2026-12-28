//! Appareils Matter de Rusty Home, reliés par matterjs-server, le serveur Matter
//! de l'Open Home Foundation.
//!
//! [`connect`] ouvre la connexion et rend de quoi envoyer des commandes et
//! recevoir les changements. La connexion se rétablit seule.

mod buttons;
mod client;
mod controller;
mod network;
mod units;

pub use client::{Config, Matter, connect};
pub use network::{Code, Network, Request};

/// Un changement venu du serveur Matter.
pub type Update = rusty_home_link::Update<Network>;
