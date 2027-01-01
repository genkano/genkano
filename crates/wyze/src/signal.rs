//! Ce qu'une caméra et un navigateur se disent pour se joindre, au format d'Amazon
//! Kinesis Video Streams.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Le nom de la caméra dans ce format.
const CAMERA: &str = "MASTER";

/// Un chemin possible entre la caméra et le navigateur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Sa description.
    pub candidate: String,
    /// La partie de l'image ou du son qu'il porte, par son nom.
    #[serde(default, rename = "sdpMid")]
    pub mid: Option<String>,
    /// La même, par son rang.
    #[serde(default, rename = "sdpMLineIndex")]
    pub line: Option<u16>,
}

/// Un message de l'un à l'autre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// Le navigateur dit ce qu'il sait recevoir, au format SDP.
    Offer(String),
    /// La caméra accepte, au format SDP.
    Answer(String),
    /// Un chemin à essayer.
    Candidate(Candidate),
}

/// Écrit un message pour la caméra.
pub(crate) fn written(signal: &Signal) -> Option<String> {
    let (action, body) = match signal {
        Signal::Offer(sdp) => ("SDP_OFFER", json!({"type": "offer", "sdp": sdp})),
        Signal::Candidate(candidate) => ("ICE_CANDIDATE", serde_json::to_value(candidate).ok()?),
        Signal::Answer(_) => return None,
    };
    let payload = BASE64_STANDARD.encode(body.to_string());
    Some(json!({"action": action, "messagePayload": payload, "recipientClientId": CAMERA}).to_string())
}

/// Lit un message de la caméra. Le reste de ce qu'elle dit ne sert à rien ici.
pub(crate) fn read(text: &str) -> Option<Signal> {
    let message: Value = serde_json::from_str(text).ok()?;
    let body = BASE64_STANDARD.decode(message["messagePayload"].as_str()?).ok()?;
    match message["messageType"].as_str()? {
        "SDP_ANSWER" => {
            let body: Value = serde_json::from_slice(&body).ok()?;
            Some(Signal::Answer(body["sdp"].as_str()?.to_owned()))
        }
        "ICE_CANDIDATE" => serde_json::from_slice(&body).ok().map(Signal::Candidate),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_written_and_read() {
        let text = written(&Signal::Offer("v=0".into())).unwrap();
        let message: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&message["action"], &message["recipientClientId"]), (&json!("SDP_OFFER"), &json!("MASTER")));
        let body = BASE64_STANDARD.decode(message["messagePayload"].as_str().unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"type": "offer", "sdp": "v=0"}));
        assert_eq!(written(&Signal::Answer("v=0".into())), None);

        let heard = |kind: &str, body: Value| {
            let payload = BASE64_STANDARD.encode(body.to_string());
            read(&json!({"messageType": kind, "messagePayload": payload}).to_string())
        };
        assert_eq!(heard("SDP_ANSWER", json!({"type": "answer", "sdp": "v=1"})), Some(Signal::Answer("v=1".into())));
        let path = json!({"candidate": "c", "sdpMid": "0", "sdpMLineIndex": 0});
        let expected = Candidate { candidate: "c".into(), mid: Some("0".into()), line: Some(0) };
        assert_eq!(heard("ICE_CANDIDATE", path), Some(Signal::Candidate(expected)));
        assert_eq!(heard("GO_AWAY", json!({})), None);
        assert_eq!(read(""), None);
    }
}
