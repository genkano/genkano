//! Les messages de Google Cast : une longueur, puis un message protobuf qui
//! contient presque toujours du JSON.

use genkano_link::wire::{Writer, fields};
use serde_json::Value;

/// Le plus long message accepté par le protocole.
const LONGEST: usize = 64 * 1024;
const SENDER: &str = "sender-0";

/// Un message lu ou à écrire.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Message {
    /// Qui parle : l'appareil lui-même, ou l'application qui joue.
    pub(crate) from: String,
    pub(crate) namespace: String,
    pub(crate) content: Value,
}

/// Écrit un message pour cette partie de l'appareil.
pub(crate) fn written(to: &str, namespace: &str, content: &Value) -> Vec<u8> {
    let message = Writer::default()
        .required(1, 0_u32)
        .text(2, SENDER)
        .text(3, to)
        .text(4, namespace)
        .required(5, 0_u32)
        .text(6, &content.to_string())
        .done();
    let length = u32::try_from(message.len()).unwrap_or(u32::MAX);
    [&length.to_be_bytes()[..], &message].concat()
}

/// Ce qui répond ne parle pas Google Cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Damaged;

/// Recolle les morceaux reçus.
#[derive(Debug, Default)]
pub(crate) struct Reader(Vec<u8>);

impl Reader {
    /// Ajoute un morceau et rend les messages complets.
    pub(crate) fn read(&mut self, piece: &[u8]) -> Result<Vec<Message>, Damaged> {
        self.0.extend(piece);
        let mut messages = Vec::new();
        while let Some((length, rest)) = self.0.split_first_chunk() {
            let length = usize::try_from(u32::from_be_bytes(*length)).unwrap_or(usize::MAX);
            if length > LONGEST {
                return Err(Damaged);
            }
            let Some(content) = rest.get(..length) else { break };
            messages.extend(message(content)?);
            self.0.drain(..4 + length);
        }
        Ok(messages)
    }
}

/// Un message binaire, ou un texte qui n'est pas du JSON, ne nous concerne pas.
fn message(bytes: &[u8]) -> Result<Option<Message>, Damaged> {
    let (mut from, mut namespace, mut content) = (String::new(), String::new(), None);
    for (field, value) in fields(bytes).ok_or(Damaged)? {
        match field {
            2 => from = value.text(),
            4 => namespace = value.text(),
            6 => content = serde_json::from_slice(value.bytes()).ok(),
            _ => {}
        }
    }
    Ok(content.map(|content| Message { from, namespace, content }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_is_written_as_expected() {
        let bytes = written("receiver-0", "urn:x", &json!({"type": "PING"}));
        let expected = [
            &[0, 0, 0, 50][..],
            b"\x08\x00\x12\x08sender-0\x1a\x0areceiver-0\x22\x05urn:x\x28\x00\x32\x0f{\"type\":\"PING\"}",
        ]
        .concat();
        assert_eq!(bytes, expected);
    }

    #[test]
    fn pieces_are_put_together() {
        let one = written("receiver-0", "urn:a", &json!({"n": 1}));
        let two = written("receiver-0", "urn:b", &json!({"n": 2}));
        let all = [one, two].concat();
        for cut in 0..all.len() {
            let mut reader = Reader::default();
            let mut read = reader.read(&all[..cut]).unwrap();
            read.extend(reader.read(&all[cut..]).unwrap());
            assert_eq!(read.iter().map(|m| m.content["n"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2], "{cut}");
            assert_eq!(read[0].from, "sender-0");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        assert_eq!(Reader::default().read(b"HTTP/1.1 400 Bad Request"), Err(Damaged));
        assert_eq!(Reader::default().read(&[0, 0, 0, 2, 0x0b, 0]), Err(Damaged));
        // Un contenu binaire est ignoré.
        assert_eq!(Reader::default().read(&[0, 0, 0, 3, 0x3a, 1, 7]), Ok(vec![]));
    }
}
