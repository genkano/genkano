//! Suit et commande les appareils d'un compte Smart Life ou Tuya Smart, sans réseau
//! ni horloge.
//!
//! Le service est celui que Tuya a ouvert pour Home Assistant, décrit par ses
//! bibliothèques libres `tuya-device-sharing-sdk` et `tuya-device-handlers`. Une
//! demande donne les appareils d'un logement et leurs valeurs, trois autres disent ce
//! que sait faire un produit, et une connexion ouverte annonce chaque changement.
//! Genkano signe et chiffre chaque demande : rien ici ne connaît le compte.

mod controller;
mod device;
mod live;
mod product;

pub use controller::{Call, Controller, Link, Lost, Method, Output, Reply, Request};

/// L'adresse du service. Genkano la remplace par celle de la région du compte.
pub const API: &str = "https://apigw.iotbing.com";
