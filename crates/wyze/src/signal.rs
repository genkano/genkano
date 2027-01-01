//! Ce qu'une caméra et un navigateur se disent pour se joindre, au format d'Amazon
//! Kinesis Video Streams.

use std::collections::BTreeSet;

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
            // Certaines caméras envoient la description sans rien autour.
            let Ok(body) = serde_json::from_slice::<Value>(&body) else {
                return String::from_utf8(body).ok().map(Signal::Answer);
            };
            Some(Signal::Answer(body["sdp"].as_str()?.to_owned()))
        }
        "ICE_CANDIDATE" => serde_json::from_slice(&body).ok().map(Signal::Candidate),
        _ => None,
    }
}

/// Retire d'une offre les formats H.264 en mode 0. Une caméra sur piles choisit l'un
/// d'eux, mais envoie ensuite ses images en mode 1 : elles arrivent, et rien ne se voit.
pub(crate) fn playable(offer: &str) -> String {
    let mut video = false;
    let lines: Vec<(bool, &str)> = offer
        .split_inclusive('\n')
        .map(|line| {
            if line.starts_with("m=") {
                video = line.starts_with("m=video ");
            }
            (video, line)
        })
        .collect();
    let video = lines.iter().filter(|(video, _)| *video);
    let formats: Vec<(&str, &str)> =
        video.filter_map(|(_, line)| line.strip_prefix("a=fmtp:")?.trim_end().split_once(' ')).collect();
    let mut gone: BTreeSet<&str> =
        formats.iter().filter(|(_, text)| text.contains("packetization-mode=0")).map(|(format, _)| *format).collect();
    if gone.is_empty() || !formats.iter().any(|(_, text)| text.contains("packetization-mode=1")) {
        return offer.to_owned();
    }
    // Ce qui répare un format part avec lui.
    let repairs: Vec<_> = formats
        .iter()
        .filter(|(_, text)| text.strip_prefix("apt=").is_some_and(|repaired| gone.contains(repaired)))
        .map(|(format, _)| *format)
        .collect();
    gone.extend(repairs);
    let mut kept = String::new();
    for (video, line) in &lines {
        if *video && line.starts_with("m=") {
            let end = &line[line.trim_end().len()..];
            let words = line.trim_end().split(' ').enumerate();
            let words: Vec<_> =
                words.filter(|(at, word)| *at < 3 || !gone.contains(word)).map(|(_, word)| word).collect();
            kept.push_str(&words.join(" "));
            kept.push_str(end);
            continue;
        }
        let format = ["a=rtpmap:", "a=fmtp:", "a=rtcp-fb:"].iter().find_map(|start| line.strip_prefix(start));
        let format = format.and_then(|rest| rest.split(' ').next());
        if !(*video && format.is_some_and(|format| gone.contains(format))) {
            kept.push_str(line);
        }
    }
    kept
}

/// Cette offre ne fait que recevoir.
pub(crate) fn only_receives(offer: &str) -> bool {
    !offer.lines().any(|line| ["a=sendrecv", "a=sendonly"].contains(&line.trim_end()))
}

/// Une caméra répond parfois qu'elle veut aussi recevoir, ce qu'un navigateur refuse.
pub(crate) fn only_sends(answer: &str) -> String {
    answer.replace("a=sendrecv", "a=sendonly")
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
        // « v=2 » en base64.
        let bare = read(r#"{"messageType":"SDP_ANSWER","messagePayload":"dj0y"}"#);
        assert_eq!(bare, Some(Signal::Answer("v=2".into())));
    }

    #[test]
    fn a_camera_is_offered_what_it_really_sends() {
        let offer = "v=0\r\nm=audio 9 RTP 96 111\r\na=rtpmap:96 opus\r\nm=video 9 RTP 96 97 98 99 100\r\n\
            a=rtpmap:96 H264\r\na=rtcp-fb:96 nack\r\na=fmtp:96 packetization-mode=0;profile-level-id=42e01f\r\n\
            a=rtpmap:97 rtx\r\na=fmtp:97 apt=96\r\na=rtpmap:98 H264\r\na=fmtp:98 packetization-mode=1\r\n\
            a=rtpmap:99 rtx\r\na=fmtp:99 apt=98\r\na=rtpmap:100 VP8\r\na=recvonly\r\n";
        let expected = "v=0\r\nm=audio 9 RTP 96 111\r\na=rtpmap:96 opus\r\nm=video 9 RTP 98 99 100\r\n\
            a=rtpmap:98 H264\r\na=fmtp:98 packetization-mode=1\r\n\
            a=rtpmap:99 rtx\r\na=fmtp:99 apt=98\r\na=rtpmap:100 VP8\r\na=recvonly\r\n";
        assert_eq!(playable(offer), expected);
        // Sans autre choix, l'offre reste entière.
        let only = "m=video 9 RTP 96\r\na=fmtp:96 packetization-mode=0\r\n";
        assert_eq!(playable(only), only);
        assert!(only_receives(offer) && !only_receives("m=audio 9 RTP 0\r\na=sendrecv\r\n"));
    }
}
