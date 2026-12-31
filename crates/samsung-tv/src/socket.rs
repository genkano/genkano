//! Juste assez de WebSocket (RFC 6455) pour la télécommande.

use crate::http::Head;

/// Un téléviseur bavard envoie au plus la liste de ses applications.
const MAX_MESSAGE: usize = 1024 * 1024;
/// Le protocole demande de brouiller ce qui part, pour protéger les relais qui
/// liraient mal : il n'y en a pas sur une connexion TLS directe.
const MASK: [u8; 4] = *b"gnkn";

const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// Ce qui répond ne parle pas WebSocket, ou refuse.
#[derive(Debug, PartialEq, Eq)]
pub struct NotSocket;

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// Le téléviseur accepte la conversation.
    Accepted,
    Text(String),
    /// À renvoyer tel quel.
    Reply(Vec<u8>),
    Closed,
}

/// Demande au téléviseur de passer de HTTP à WebSocket.
pub fn hello(path: &str) -> Vec<u8> {
    format!(
        "GET {path} HTTP/1.1\r\nHost: television\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: R2Vua2Fuby1nZW5rYW5vIQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
    .into_bytes()
}

fn frame(kind: u8, content: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x80 | kind];
    match (u8::try_from(content.len()), u16::try_from(content.len())) {
        (Ok(length @ 0..126), _) => bytes.push(0x80 | length),
        (_, Ok(length)) => {
            bytes.push(0x80 | 126);
            bytes.extend(length.to_be_bytes());
        }
        _ => {
            bytes.push(0x80 | 127);
            bytes.extend((content.len() as u64).to_be_bytes());
        }
    }
    bytes.extend(MASK);
    bytes.extend(content.iter().zip(MASK.iter().cycle()).map(|(byte, mask)| byte ^ mask));
    bytes
}

pub fn text(content: &str) -> Vec<u8> {
    frame(TEXT, content.as_bytes())
}

/// Le téléviseur répond s'il est toujours là.
pub fn ping() -> Vec<u8> {
    frame(PING, &[])
}

/// Lit ce que le téléviseur envoie, par morceaux.
#[derive(Debug, Default)]
pub struct Reader {
    accepted: bool,
    received: Vec<u8>,
    /// Le début d'un message en plusieurs parties.
    started: Vec<u8>,
}

impl Reader {
    pub fn read(&mut self, data: &[u8]) -> Result<Vec<Heard>, NotSocket> {
        self.received.extend_from_slice(data);
        let mut all = Vec::new();
        if !self.accepted {
            let Some(head) = Head::read(&self.received).map_err(|_| NotSocket)? else { return Ok(all) };
            if head.status != 101 {
                return Err(NotSocket);
            }
            let length = head.length;
            self.received.drain(..length);
            self.accepted = true;
            all.push(Heard::Accepted);
        }
        while let Some((first, content, length)) = piece(&self.received)? {
            let (last, kind) = (first & 0x80 != 0, first & 0x0f);
            match kind {
                0..=2 => {
                    if self.started.len() + content.len() > MAX_MESSAGE {
                        return Err(NotSocket);
                    }
                    self.started.extend_from_slice(content);
                    if last {
                        let whole = std::mem::take(&mut self.started);
                        all.push(Heard::Text(String::from_utf8_lossy(&whole).into_owned()));
                    }
                }
                CLOSE => all.push(Heard::Closed),
                PING => all.push(Heard::Reply(frame(PONG, content))),
                PONG => {}
                _ => return Err(NotSocket),
            }
            self.received.drain(..length);
        }
        Ok(all)
    }
}

/// Le premier octet d'une partie, son contenu et sa longueur totale.
type Piece<'a> = (u8, &'a [u8], usize);

/// Rend `None` tant que la partie n'est pas complète.
fn piece(bytes: &[u8]) -> Result<Option<Piece<'_>>, NotSocket> {
    let &[first, second, ref rest @ ..] = bytes else { return Ok(None) };
    // Seul le client brouille ce qu'il envoie.
    if second & 0x80 != 0 {
        return Err(NotSocket);
    }
    let (length, start) = match second {
        126 => {
            let Some(length) = rest.first_chunk() else { return Ok(None) };
            (usize::from(u16::from_be_bytes(*length)), 4)
        }
        127 => {
            let Some(length) = rest.first_chunk() else { return Ok(None) };
            (usize::try_from(u64::from_be_bytes(*length)).map_err(|_| NotSocket)?, 10)
        }
        short => (short.into(), 2),
    };
    if length > MAX_MESSAGE {
        return Err(NotSocket);
    }
    Ok(bytes.get(start..start + length).map(|content| (first, content, start + length)))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const ACCEPTED: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n";

    /// Une partie envoyée par le téléviseur.
    pub fn said(first: u8, content: &[u8]) -> Vec<u8> {
        let mut bytes = vec![first];
        match content.len() {
            length @ 0..126 => bytes.push(length as u8),
            length @ 126..65_536 => {
                bytes.push(126);
                bytes.extend((length as u16).to_be_bytes());
            }
            length => {
                bytes.push(127);
                bytes.extend((length as u64).to_be_bytes());
            }
        }
        bytes.extend(content);
        bytes
    }

    /// Le texte d'une partie envoyée par Genkano.
    pub fn plain(sent: &[u8]) -> (u8, String) {
        let start = match sent[1] & 0x7f {
            126 => 4,
            127 => 10,
            _ => 2,
        };
        let (mask, content) = sent[start..].split_at(4);
        let content = content.iter().zip(mask.iter().cycle()).map(|(byte, mask)| byte ^ mask).collect();
        (sent[0] & 0x0f, String::from_utf8(content).unwrap())
    }

    #[test]
    fn messages_are_read_piece_by_piece() {
        let long = "é".repeat(40_000);
        let all = [
            ACCEPTED.to_vec(),
            said(0x81, b"un"),
            said(0x01, b"de"),
            said(0x89, b"la"),
            said(0x80, b"ux"),
            said(0x81, &[b'a'; 200]),
            said(0x81, long.as_bytes()),
            said(0x8a, b""),
            said(0x88, b""),
        ]
        .concat();
        let expected = [
            Heard::Accepted,
            Heard::Text("un".into()),
            Heard::Reply(frame(PONG, b"la")),
            Heard::Text("deux".into()),
            Heard::Text("a".repeat(200)),
            Heard::Text(long),
            Heard::Closed,
        ];
        assert_eq!(Reader::default().read(&all).unwrap(), expected);
        let mut reader = Reader::default();
        let slow: Vec<_> = all[..400].chunks(1).flat_map(|byte| reader.read(byte).unwrap()).collect();
        assert_eq!(slow, expected[..5]);
    }

    #[test]
    fn what_leaves_is_masked() {
        for length in [3, 300, 70_000] {
            let content = "a".repeat(length);
            assert_eq!(plain(&text(&content)), (TEXT, content));
        }
        assert_eq!(plain(&ping()), (PING, String::new()));
    }

    #[test]
    fn something_else_is_refused() {
        let refused = |bytes: &[u8]| Reader::default().read(bytes) == Err(NotSocket);
        assert!(refused(b"HTTP/1.1 404 Not Found\r\n\r\n"));
        assert!(refused(b"\x16\x03\x01"));
        for wrong in [&[0x81, 0x81][..], &[0x83, 0], &[0x81, 127, 0, 0, 1, 0, 0, 0, 0, 0]] {
            assert!(refused(&[ACCEPTED, wrong].concat()));
        }
    }
}
