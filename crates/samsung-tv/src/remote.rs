//! Les messages de la télécommande, en JSON.

use serde::Deserialize;
use serde_json::{Value, json};

/// Le nom montré par le téléviseur est « Genkano », en base 64.
const PATH: &str = "/api/v2/channels/samsung.remote.control?name=R2Vua2Fubw==";
const MAX_TOKEN: usize = 64;

/// L'adresse de la télécommande, avec le jeton qui rappelle l'accord.
pub fn path(token: Option<&str>) -> String {
    token.map_or_else(|| PATH.to_owned(), |token| format!("{PATH}&token={token}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Power,
    Home,
    Back,
    Source,
}

/// Un appui sur une touche.
pub fn press(key: Key) -> String {
    let key = match key {
        Key::Power => "KEY_POWER",
        Key::Home => "KEY_HOME",
        Key::Back => "KEY_RETURN",
        Key::Source => "KEY_SOURCE",
    };
    let params = json!({"Cmd": "Click", "DataOfCmd": key, "Option": "false", "TypeOfRemote": "SendRemoteKey"});
    json!({"method": "ms.remote.control", "params": params}).to_string()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// La personne a donné son accord, maintenant ou avant.
    Welcome(Option<String>),
    /// La personne, ou le téléviseur, a refusé.
    Refused,
    /// Personne n'a répondu à l'écran, ou le téléviseur dort.
    Unanswered,
    Nothing,
}

#[derive(Deserialize)]
struct Message {
    event: String,
    #[serde(default)]
    data: Value,
}

pub fn heard(text: &str) -> Heard {
    let Ok(Message { event, data }) = serde_json::from_str(text) else { return Heard::Nothing };
    match event.as_str() {
        "ms.channel.connect" => {
            let token = match &data["token"] {
                Value::String(token) => Some(token.clone()),
                Value::Number(token) => Some(token.to_string()),
                _ => None,
            };
            // Il entre dans une adresse : rien d'autre que des chiffres et des lettres.
            let safe = |token: &String| {
                (1..=MAX_TOKEN).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_alphanumeric())
            };
            Heard::Welcome(token.filter(safe))
        }
        "ms.channel.unauthorized" => Heard::Refused,
        "ms.channel.timeOut" => Heard::Unanswered,
        _ => Heard::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_understood() {
        let connect =
            |token: &str| heard(&format!(r#"{{"event":"ms.channel.connect","data":{{"id":"a","token":{token}}}}}"#));
        assert_eq!(connect(r#""12345678""#), Heard::Welcome(Some("12345678".into())));
        assert_eq!(connect("12345678"), Heard::Welcome(Some("12345678".into())));
        for none in [r#""1&name=a""#, r#""""#, "null"] {
            assert_eq!(connect(none), Heard::Welcome(None));
        }
        assert_eq!(heard(r#"{"event":"ms.channel.unauthorized"}"#), Heard::Refused);
        assert_eq!(heard(r#"{"event":"ms.channel.timeOut"}"#), Heard::Unanswered);
        assert_eq!(heard(r#"{"event":"ed.edenTV.update","data":{}}"#), Heard::Nothing);
        assert_eq!(heard("<html>"), Heard::Nothing);
    }

    #[test]
    fn a_key_is_written() {
        let sent: Value = serde_json::from_str(&press(Key::Back)).unwrap();
        assert_eq!(
            (&sent["method"], &sent["params"]["DataOfCmd"]),
            (&json!("ms.remote.control"), &json!("KEY_RETURN"))
        );
        assert!(path(Some("12")).ends_with("==&token=12") && path(None).ends_with("=="));
    }
}
