//! Les demandes qui changent le réseau Zigbee, comme Zigbee2MQTT les attend.

use genkano_link::Request;
use serde_json::{Value, json};

/// La durée d'ouverture du réseau, la plus longue que Zigbee permet.
const OPEN_S: u32 = 254;
const NAME_MAX: usize = 100;

/// Le sujet, sous `bridge/request/`, et le contenu d'une demande. Rien pour ce
/// que Zigbee ne sait pas faire.
pub(crate) fn message(request: &Request, transaction: &str) -> Option<(&'static str, Value)> {
    Some(match request {
        // Un appareil Zigbee entre sans code, quand le réseau est ouvert.
        Request::Add(_) | Request::Pair { .. } | Request::Link { .. } => return None,
        Request::Open(open) => {
            ("permit_join", json!({"time": if *open { OPEN_S } else { 0 }, "transaction": transaction}))
        }
        Request::Rename { address, name } => {
            ("device/rename", json!({"from": address, "to": name.trim(), "transaction": transaction}))
        }
        Request::Remove { address, force } => {
            ("device/remove", json!({"id": address, "force": force, "transaction": transaction}))
        }
    })
}

/// Un appareil sur pile peut mettre longtemps à répondre à un retrait.
pub(crate) fn delay_ms(request: &Request) -> u64 {
    if matches!(request, Request::Remove { .. }) { 60_000 } else { 10_000 }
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
