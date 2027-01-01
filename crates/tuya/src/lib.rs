//! Suit et commande les appareils d'un compte Smart Life ou Tuya Smart, sans réseau
//! ni horloge.
//!
//! Le service est celui que Tuya a ouvert pour Home Assistant, décrit par ses
//! bibliothèques libres `tuya-device-sharing-sdk` et `tuya-device-handlers`. Une
//! demande donne les appareils d'un logement et leurs valeurs, trois autres disent ce
//! que sait faire un produit, et une connexion ouverte annonce chaque changement.
//! Chaque demande est signée et chiffrée avec la session du compte, gardée par
//! l'extension.

mod account;
mod controller;
mod device;
mod live;
mod product;
mod seal;

pub use account::{Account, Action, Request, Step, USER_CODE};
pub use controller::{Link, Lost, Output, Reply};

/// L'adresse du service avant de connaître la région du compte.
pub(crate) const API: &str = "https://apigw.iotbing.com";
/// Le programme que Tuya reconnaît, et sa façon de demander l'accord.
pub(crate) const CLIENT: &str = "HA_3y9q4ak7g4ephrvke";
pub(crate) const SCHEMA: &str = "haauthorize";
/// Les domaines de Tuya, pour ses régions et ses messages. Les mêmes que dans la fiche.
pub(crate) const DOMAINS: [&str; 4] = ["tuyacn.com", "tuyaeu.com", "tuyain.com", "tuyaus.com"];
