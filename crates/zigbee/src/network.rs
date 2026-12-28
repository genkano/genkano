//! Le réseau Zigbee : ses appareils physiques et les demandes qui le changent.

use rusty_home_link::Node;
use serde_json::{Value, json};

/// La durée d'ouverture du réseau, la plus longue que Zigbee permet.
const OPEN_S: u32 = 254;
const NAME_MAX: usize = 100;

/// Le réseau Zigbee, tel que Zigbee2MQTT le décrit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Network {
    /// De nouveaux appareils peuvent entrer jusqu'à ce moment, en millisecondes
    /// depuis l'époque Unix.
    pub open_until_ms: Option<u64>,
    /// Zigbee2MQTT contrôle lui-même la présence des appareils.
    pub availability: bool,
    /// Les appareils physiques, par adresse.
    pub nodes: Vec<Node>,
}

/// Une demande à Zigbee2MQTT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Ouvre le réseau aux nouveaux appareils pendant environ quatre minutes, ou le ferme.
    Open(bool),
    /// Change le nom d'un appareil.
    Rename {
        /// L'adresse de l'appareil.
        address: String,
        /// Son nouveau nom.
        name: String,
    },
    /// Retire un appareil du réseau.
    Remove {
        /// L'adresse de l'appareil.
        address: String,
        /// L'oublie même s'il ne répond pas.
        force: bool,
    },
}

impl Request {
    /// Le sujet, sous `bridge/request/`, et le contenu de la demande.
    pub(crate) fn message(&self, transaction: &str) -> (&'static str, Value) {
        match self {
            Self::Open(open) => {
                ("permit_join", json!({"time": if *open { OPEN_S } else { 0 }, "transaction": transaction}))
            }
            Self::Rename { address, name } => {
                ("device/rename", json!({"from": address, "to": name.trim(), "transaction": transaction}))
            }
            Self::Remove { address, force } => {
                ("device/remove", json!({"id": address, "force": force, "transaction": transaction}))
            }
        }
    }

    /// Un appareil sur pile peut mettre longtemps à répondre à un retrait.
    pub(crate) fn delay_ms(&self) -> u64 {
        if matches!(self, Self::Remove { .. }) { 60_000 } else { 10_000 }
    }
}

/// Les règles de Zigbee2MQTT. Le nom sert aussi de sujet MQTT, où `bridge` est réservé.
pub(crate) fn valid_name(name: &str) -> bool {
    let name = name.trim();
    let digits_end = name.rsplit_once('/').is_some_and(|(_, end)| end.bytes().all(|byte| byte.is_ascii_digit()));
    (1..=NAME_MAX).contains(&name.chars().count())
        && !name.starts_with('/')
        && !digits_end
        && !name.contains(|c: char| c.is_control() || matches!(c, '+' | '#'))
        && name.split('/').next() != Some("bridge")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_rules_of_zigbee2mqtt() {
        for name in ["Lustre", "salon/lustre", "lampe 2", " bridge du salon "] {
            assert!(valid_name(name), "{name}");
        }
        let long = "a".repeat(NAME_MAX + 1);
        for name in ["", "  ", "/a", "a/", "a/2", "a+b", "a#", "a\nb", "bridge", "bridge/info", &long] {
            assert!(!valid_name(name), "{name}");
        }
    }
}
