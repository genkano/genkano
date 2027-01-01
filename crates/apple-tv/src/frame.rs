//! Le découpage et le chiffrement des messages d'une connexion.

use crate::crypto::{self, Key};
use crate::opack::{Unreadable, Value};

/// Aucun message utile n'approche cette taille.
const LARGEST: usize = 256 * 1024;
const HEADER: usize = 4;
const TAG: usize = 16;

/// Le genre d'un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kind(pub(crate) u8);

impl Kind {
    pub(crate) const SETUP_START: Self = Self(3);
    pub(crate) const SETUP_NEXT: Self = Self(4);
    pub(crate) const VERIFY_START: Self = Self(5);
    pub(crate) const VERIFY_NEXT: Self = Self(6);
    pub(crate) const MESSAGE: Self = Self(8);
}

/// Les clés d'une connexion : ce que Genkano écrit, et ce que l'appareil écrit.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Keys {
    pub(crate) ours: Key,
    pub(crate) theirs: Key,
}

#[cfg(any(test, feature = "simulated"))]
impl Keys {
    /// Les mêmes, vues par l'autre bout de la connexion.
    pub(crate) fn mirrored(self) -> Self {
        Self { ours: self.theirs, theirs: self.ours }
    }
}

/// Une connexion, d'abord en clair, puis chiffrée.
#[derive(Default)]
pub(crate) struct Wire {
    received: Vec<u8>,
    keys: Option<Keys>,
    sent: u64,
    read: u64,
}

impl Wire {
    /// Chiffre tout ce qui suit.
    pub(crate) fn encrypt(&mut self, keys: Keys) {
        self.keys = Some(keys);
        (self.sent, self.read) = (0, 0);
    }

    pub(crate) fn write(&mut self, kind: Kind, value: &Value) -> Vec<u8> {
        let content = value.written();
        let header = |length: usize| {
            let [.., a, b, c] = (length as u32).to_be_bytes();
            [kind.0, a, b, c]
        };
        let sealed = self.keys.as_ref().and_then(|keys| {
            crypto::sealed(&keys.ours, crypto::turn(self.sent), &content, &header(content.len() + TAG))
        });
        if sealed.is_some() {
            self.sent += 1;
        }
        let content = sealed.unwrap_or(content);
        [&header(content.len())[..], &content].concat()
    }

    pub(crate) fn push(&mut self, data: &[u8]) {
        self.received.extend(data);
    }

    /// Le prochain message entier, s'il est arrivé. Un message vide ne dit rien.
    pub(crate) fn next(&mut self) -> Result<Option<(Kind, Value)>, Unreadable> {
        loop {
            let Some(&header @ [kind, a, b, c]) = self.received.first_chunk::<HEADER>() else { return Ok(None) };
            let length = u32::from_be_bytes([0, a, b, c]) as usize;
            if length > LARGEST {
                return Err(Unreadable);
            }
            let Some(content) = self.received.get(HEADER..HEADER + length) else { return Ok(None) };
            let content = match &self.keys {
                Some(keys) if length > 0 => {
                    let nonce = crypto::turn(self.read);
                    self.read += 1;
                    crypto::opened(&keys.theirs, nonce, content, &header).ok_or(Unreadable)?
                }
                _ => content.to_vec(),
            };
            self.received.drain(..HEADER + length);
            if !content.is_empty() {
                return Value::read(&content).map(|value| Some((Kind(kind), value)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_cut_and_sealed() {
        let (mut here, mut there) = (Wire::default(), Wire::default());
        let first = here.write(Kind::SETUP_START, &Value::Int(1));
        assert_eq!(first, [3, 0, 0, 1, 9]);
        let keys = Keys { ours: [1; 32], theirs: [2; 32] };
        here.encrypt(keys.clone());
        let second = here.write(Kind::MESSAGE, &"bonjour".into());
        let third = here.write(Kind::MESSAGE, &"encore".into());
        there.push(&first);
        // Un message vide garde la connexion ouverte.
        there.push(&[1, 0, 0, 0]);
        assert_eq!(there.next(), Ok(Some((Kind::SETUP_START, Value::Int(1)))));
        assert_eq!(there.next(), Ok(None));
        there.encrypt(keys.mirrored());
        for byte in [second, third].concat() {
            there.push(&[byte]);
        }
        assert_eq!(there.next(), Ok(Some((Kind::MESSAGE, "bonjour".into()))));
        assert_eq!(there.next(), Ok(Some((Kind::MESSAGE, "encore".into()))));
        assert_eq!(there.next(), Ok(None));
        // Un message déjà lu, ou changé en route, ne passe pas.
        let mut again = here.write(Kind::MESSAGE, &Value::Null);
        again[4] ^= 1;
        there.push(&again);
        assert_eq!(there.next(), Err(Unreadable));
        let mut page = Wire::default();
        page.push(b"HTTP/1.1 400");
        assert_eq!(page.next(), Err(Unreadable));
    }
}
