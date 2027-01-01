//! Les messages échangés une fois la connexion chiffrée.

use crate::opack::{Value, map};

const EVENT: u64 = 1;
const REQUEST: u64 = 2;
const REPLY: u64 = 3;

/// Les touches de la télécommande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Back = 5,
    Home = 7,
    Sleep = 12,
    Wake = 13,
    PlayPause = 14,
}

/// Ce que l'appareil sait faire en ce moment avec ce qu'il joue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Controls(u64);

impl Controls {
    const PLAY: u64 = 0x1;
    const PAUSE: u64 = 0x2;
    const VOLUME: u64 = 0x100;

    pub(crate) fn volume(self) -> bool {
        self.0 & Self::VOLUME != 0
    }

    /// L'appareil ne dit pas s'il joue : il dit s'il peut lire ou mettre en pause.
    /// Certaines applications offrent toujours les deux.
    pub(crate) fn playing(self) -> Option<bool> {
        match (self.0 & Self::PLAY != 0, self.0 & Self::PAUSE != 0) {
            (false, playing) => Some(playing),
            (true, false) => Some(false),
            (true, true) => None,
        }
    }
}

/// Un message de l'appareil.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Heard {
    /// La réponse à la demande qui porte ce numéro, ou `None` s'il la refuse.
    Reply(u64, Option<Value>),
    /// Il est éveillé, ou en veille.
    Awake(bool),
    Controls(Controls),
    Nothing,
}

pub(crate) fn request(name: &str, number: u64, content: Value) -> Value {
    written(name, number, REQUEST, content)
}

/// Demande à recevoir les évènements qui portent ce nom.
pub(crate) fn interest(event: &str, number: u64) -> Value {
    written("_interest", number, EVENT, map([("_regEvents", Value::List(vec![event.into()]))]))
}

fn written(name: &str, number: u64, kind: u64, content: Value) -> Value {
    map([("_i", name.into()), ("_t", kind.into()), ("_c", content), ("_x", number.into())])
}

/// Appuie sur une touche, ou la relâche.
pub(crate) fn key(key: Key, down: bool) -> Value {
    map([("_hBtS", Value::Int(if down { 1 } else { 2 })), ("_hidC", Value::Int(key as u64))])
}

/// L'état de veille, tel que l'appareil l'écrit.
pub(crate) fn awake(content: &Value) -> Option<bool> {
    match content.get("state")?.int()? {
        1 => Some(false),
        2..=4 => Some(true),
        _ => None,
    }
}

pub(crate) fn heard(value: &Value) -> Heard {
    let content = value.get("_c");
    match value.get("_t").and_then(Value::int) {
        Some(REPLY) => {
            let Some(number) = value.get("_x").and_then(Value::int) else { return Heard::Nothing };
            let refused = value.get("_em").is_some() || value.get("_ec").is_some();
            Heard::Reply(number, (!refused).then(|| content.cloned().unwrap_or(Value::Null)))
        }
        Some(EVENT) => match value.get("_i").and_then(Value::text) {
            Some("SystemStatus" | "TVSystemStatus") => content.and_then(awake).map_or(Heard::Nothing, Heard::Awake),
            Some("_iMC") => {
                let controls = content.and_then(|content| content.get("_mcF")).and_then(Value::int);
                controls.map_or(Heard::Nothing, |controls| Heard::Controls(Controls(controls)))
            }
            _ => Heard::Nothing,
        },
        _ => Heard::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_tell_what_plays() {
        assert_eq!(Controls(0).playing(), Some(false));
        assert_eq!(Controls(0x101).playing(), Some(false));
        assert_eq!(Controls(0x2).playing(), Some(true));
        assert_eq!(Controls(0x3).playing(), None);
        assert!(Controls(0x102).volume() && !Controls(0x2).volume());
    }

    #[test]
    fn an_event_and_a_refusal_are_understood() {
        let event = |name: &str, content| written(name, 1, EVENT, content);
        assert_eq!(heard(&event("TVSystemStatus", map([("state", 1.into())]))), Heard::Awake(false));
        assert_eq!(heard(&event("SystemStatus", map([("state", 3.into())]))), Heard::Awake(true));
        assert_eq!(heard(&event("SystemStatus", map([("state", 9.into())]))), Heard::Nothing);
        assert_eq!(heard(&event("_iMC", map([("_mcF", 2.into())]))), Heard::Controls(Controls(2)));
        let refused = map([("_i", "_mcc".into()), ("_t", 3.into()), ("_x", 7.into()), ("_em", "No handler".into())]);
        assert_eq!(heard(&refused), Heard::Reply(7, None));
        assert_eq!(heard(&Value::Null), Heard::Nothing);
    }
}
