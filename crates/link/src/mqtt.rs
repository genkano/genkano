//! MQTT 3.1.1, sans réseau : ce qu'il faut envoyer au courtier d'un service, et ce que
//! veulent dire les octets reçus.

/// Un message plus long n'est pas pour une maison.
const MAX_PACKET: usize = 1024 * 1024;

/// Ce que dit le courtier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// Il accepte la connexion. Les sujets sont à suivre de nouveau.
    Welcome,
    /// Il la refuse : le nom, le mot de passe ou le certificat ne va pas.
    Refused,
    /// Un message, sur un des sujets suivis.
    Message {
        /// Son sujet.
        topic: String,
        /// Son contenu.
        payload: Vec<u8>,
    },
    /// Des octets à renvoyer tout de suite : le courtier attend un accusé.
    Reply(Vec<u8>),
    /// Il a reçu le message publié sous ce numéro.
    Taken(u16),
}

/// Le courtier ne suit pas le protocole, ou ne répond plus. La connexion est à fermer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lost;

/// Comment se présenter.
#[derive(Debug, Clone, Copy)]
pub struct Hello<'a> {
    /// Le nom de cette connexion. Le courtier ferme l'ancienne qui porte le même.
    pub client: &'a str,
    /// Le nom d'utilisateur.
    pub user: &'a str,
    /// Son mot de passe, s'il en faut un.
    pub password: Option<&'a str>,
    /// En secondes, le silence après lequel le courtier est interrogé.
    pub alive_s: u16,
}

/// Une connexion, de son ouverture à sa fermeture.
#[derive(Debug)]
pub struct Talk {
    received: Vec<u8>,
    welcomed: bool,
    alive_ms: u64,
    said_ms: u64,
    heard_ms: u64,
    last: u16,
}

fn text(out: &mut Vec<u8>, text: &[u8]) {
    let length = u16::try_from(text.len()).unwrap_or(u16::MAX);
    out.extend(length.to_be_bytes());
    out.extend(&text[..length.into()]);
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let (mut out, mut left) = (vec![kind], body.len());
    loop {
        let byte = u8::try_from(left % 128).unwrap_or_default();
        left /= 128;
        out.push(if left > 0 { byte | 0x80 } else { byte });
        if left == 0 {
            break;
        }
    }
    out.extend(body);
    out
}

impl Talk {
    /// La connexion vient de s'ouvrir. Rend aussi les premiers octets à envoyer.
    pub fn new(hello: &Hello<'_>, now_ms: u64) -> (Self, Vec<u8>) {
        let mut body = Vec::new();
        text(&mut body, b"MQTT");
        // Version 3.1.1, sans rien reprendre d'une connexion d'avant.
        body.extend([4, if hello.password.is_some() { 0b1100_0010 } else { 0b1000_0010 }]);
        body.extend(hello.alive_s.to_be_bytes());
        for part in [Some(hello.client), Some(hello.user), hello.password].into_iter().flatten() {
            text(&mut body, part.as_bytes());
        }
        let alive_ms = u64::from(hello.alive_s).max(1) * 1000;
        let talk = Self { received: Vec::new(), welcomed: false, alive_ms, said_ms: now_ms, heard_ms: now_ms, last: 0 };
        (talk, packet(0x10, &body))
    }

    /// Le courtier a accepté la connexion.
    pub fn is_welcome(&self) -> bool {
        self.welcomed
    }

    fn number(&mut self) -> u16 {
        // Zéro n'est pas un numéro.
        self.last = self.last.checked_add(1).unwrap_or(1);
        self.last
    }

    /// Les octets qui suivent ces sujets. `sure` demande un accusé de réception pour
    /// chaque message (qualité 1).
    pub fn subscribe<'a>(&mut self, topics: impl IntoIterator<Item = &'a str>, sure: bool) -> Vec<u8> {
        let mut body = self.number().to_be_bytes().to_vec();
        for topic in topics {
            text(&mut body, topic.as_bytes());
            body.push(sure.into());
        }
        packet(0x82, &body)
    }

    /// Les octets qui publient un message avec accusé de réception (qualité 1), et son
    /// numéro, que rend [`Heard::Taken`].
    pub fn publish(&mut self, topic: &str, payload: &[u8]) -> (u16, Vec<u8>) {
        let number = self.number();
        let mut body = Vec::new();
        text(&mut body, topic.as_bytes());
        body.extend(number.to_be_bytes());
        body.extend(payload);
        (number, packet(0x32, &body))
    }

    /// Des octets arrivent, coupés n'importe où.
    pub fn received(&mut self, bytes: &[u8], now_ms: u64) -> Result<Vec<Heard>, Lost> {
        self.heard_ms = now_ms;
        self.received.extend(bytes);
        let (mut all, mut at) = (Vec::new(), 0);
        while let Some(Whole { kind, body, size }) = Whole::first(&self.received[at..])? {
            understood(kind, body, &mut all)?;
            at += size;
        }
        self.received.drain(..at);
        self.welcomed |= all.contains(&Heard::Welcome);
        Ok(all)
    }

    /// Du temps a passé. Rend les octets à envoyer, s'il en faut.
    pub fn timer(&mut self, now_ms: u64) -> Result<Option<Vec<u8>>, Lost> {
        if now_ms >= self.end_ms() {
            return Err(Lost);
        }
        if now_ms < self.ping_ms() {
            return Ok(None);
        }
        self.said_ms = now_ms;
        Ok(self.welcomed.then(|| packet(0xC0, &[])))
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> u64 {
        self.ping_ms().min(self.end_ms())
    }

    fn ping_ms(&self) -> u64 {
        self.said_ms.saturating_add(self.alive_ms / 2)
    }

    fn end_ms(&self) -> u64 {
        self.heard_ms.saturating_add(self.alive_ms + self.alive_ms / 4)
    }
}

/// Un message entier.
struct Whole<'a> {
    kind: u8,
    body: &'a [u8],
    /// Sa taille, en-tête compris.
    size: usize,
}

impl<'a> Whole<'a> {
    /// Le premier message de ces octets, s'il est arrivé en entier.
    fn first(bytes: &'a [u8]) -> Result<Option<Self>, Lost> {
        let Some((&kind, rest)) = bytes.split_first() else { return Ok(None) };
        let mut length = 0;
        for (at, byte) in rest.iter().enumerate() {
            if at > 3 {
                return Err(Lost);
            }
            length |= usize::from(byte & 0x7F) << (7 * at);
            if byte & 0x80 == 0 {
                if length > MAX_PACKET {
                    return Err(Lost);
                }
                let start = at + 1;
                return Ok(rest.get(start..start + length).map(|body| Self { kind, body, size: 1 + start + length }));
            }
        }
        Ok(None)
    }
}

fn split(bytes: &[u8]) -> Result<(u16, &[u8]), Lost> {
    let (number, rest) = bytes.split_first_chunk::<2>().ok_or(Lost)?;
    Ok((u16::from_be_bytes(*number), rest))
}

fn understood(kind: u8, body: &[u8], all: &mut Vec<Heard>) -> Result<(), Lost> {
    match kind >> 4 {
        2 => all.push(if body.get(1) == Some(&0) { Heard::Welcome } else { Heard::Refused }),
        3 => {
            let (length, rest) = split(body)?;
            let (topic, mut payload) = rest.split_at_checked(length.into()).ok_or(Lost)?;
            // La qualité 2 n'est jamais demandée.
            if kind & 0b110 != 0 {
                let (number, rest) = split(payload)?;
                payload = rest;
                all.push(Heard::Reply(packet(0x40, &number.to_be_bytes())));
            }
            let topic = String::from_utf8_lossy(topic).into_owned();
            all.push(Heard::Message { topic, payload: payload.to_vec() });
        }
        4 => all.push(Heard::Taken(split(body)?.0)),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(password: Option<&str>) -> (Talk, Vec<u8>) {
        Talk::new(&Hello { client: "a", user: "b", password, alive_s: 60 }, 0)
    }

    #[test]
    fn packets_are_written_as_mqtt_says() {
        let (mut talk, hello) = talk(Some("c"));
        assert_eq!(hello, *b"\x10\x13\x00\x04MQTT\x04\xC2\x00\x3C\x00\x01a\x00\x01b\x00\x01c");
        assert_eq!(super::tests::talk(None).1, *b"\x10\x10\x00\x04MQTT\x04\x82\x00\x3C\x00\x01a\x00\x01b");
        assert_eq!(talk.subscribe(["a/b"], false), *b"\x82\x08\x00\x01\x00\x03a/b\x00");
        assert_eq!(talk.subscribe(["c"], true), *b"\x82\x06\x00\x02\x00\x01c\x01");
        assert_eq!(talk.publish("c", b"xy"), (3, b"\x32\x07\x00\x01c\x00\x03xy".to_vec()));
        talk.last = u16::MAX;
        assert_eq!(talk.publish("c", b"").0, 1);
        assert_eq!(packet(0x30, &[0; 321])[..3], [0x30, 0xC1, 0x02]);
    }

    #[test]
    fn packets_are_read_in_pieces() {
        let mut body = b"\x00\x03a/b".to_vec();
        body.extend([b'x'; 300]);
        let mut sent = b"\x20\x02\x00\x00\x90\x03\x00\x01\x00".to_vec();
        sent.extend(packet(0x30, &body));
        sent.extend(b"\x32\x06\x00\x01c\x00\x07y\x40\x02\x00\x05\xD0\x00");
        let message = |topic: &str, payload: Vec<u8>| Heard::Message { topic: topic.into(), payload };
        for size in [1, 7, sent.len()] {
            let (mut talk, _) = talk(None);
            let all: Vec<_> = sent.chunks(size).flat_map(|part| talk.received(part, 0).unwrap()).collect();
            let expected = [
                Heard::Welcome,
                message("a/b", vec![b'x'; 300]),
                Heard::Reply(b"\x40\x02\x00\x07".to_vec()),
                message("c", b"y".to_vec()),
                Heard::Taken(5),
            ];
            assert_eq!(all, expected);
            assert!(talk.received.is_empty() && talk.is_welcome());
        }
        for (bytes, heard) in [
            (&b"\x20\x02\x00\x05"[..], Ok(vec![Heard::Refused])),
            (&[0x30, 0xFF, 0xFF, 0xFF, 0xFF, 1], Err(Lost)),
            (&[0x30, 1, 0], Err(Lost)),
            (&[0x30, 3, 0, 5, 0], Err(Lost)),
        ] {
            assert_eq!(talk(None).0.received(bytes, 0), heard);
        }
    }

    #[test]
    fn a_silent_broker_is_asked_then_left() {
        let (mut talk, _) = talk(None);
        talk.received(b"\x20\x02\x00\x00", 0).unwrap();
        assert_eq!((talk.wake_ms(), talk.timer(29_999)), (30_000, Ok(None)));
        assert_eq!(talk.timer(30_000), Ok(Some(vec![0xC0, 0])));
        talk.received(&[0xD0, 0], 31_000).unwrap();
        assert_eq!(talk.timer(80_000), Ok(Some(vec![0xC0, 0])));
        assert_eq!((talk.wake_ms(), talk.timer(106_000)), (106_000, Err(Lost)));
    }
}
