//! Chaque message protobuf est précédé de sa longueur.

use genkano_link::wire::{Value, fields, put_varint, varint};

/// Les vrais messages tiennent dans quelques centaines d'octets.
const LONGEST: u64 = 64 * 1024;

pub(crate) fn written(message: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(message.len() + 2);
    put_varint(&mut bytes, message.len() as u64);
    bytes.extend(message);
    bytes
}

/// Ce qui répond ne parle pas comme un téléviseur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Damaged;

/// Recolle les morceaux reçus.
#[derive(Debug, Default)]
pub(crate) struct Reader(Vec<u8>);

impl Reader {
    /// Ajoute un morceau et rend les messages complets.
    pub(crate) fn read(&mut self, piece: &[u8]) -> Result<Vec<Vec<u8>>, Damaged> {
        self.0.extend(piece);
        let mut messages = Vec::new();
        loop {
            let Some((length, rest)) = varint(&self.0) else {
                return if self.0.len() < 10 { Ok(messages) } else { Err(Damaged) };
            };
            if length > LONGEST {
                return Err(Damaged);
            }
            let Some(content) = usize::try_from(length).ok().and_then(|length| rest.get(..length)) else {
                return Ok(messages);
            };
            let used = self.0.len() - rest.len() + content.len();
            messages.push(content.to_vec());
            self.0.drain(..used);
        }
    }
}

/// Un champ d'un message, ou `None` s'il est absent.
pub(crate) fn field(message: &[u8], wanted: u32) -> Option<Value<'_>> {
    fields(message)?.into_iter().find(|(field, _)| *field == wanted).map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_are_put_together() {
        let all = [written(&[7; 200]), written(&[]), written(b"fin")].concat();
        for cut in 0..all.len() {
            let mut reader = Reader::default();
            let mut read = reader.read(&all[..cut]).unwrap();
            read.extend(reader.read(&all[cut..]).unwrap());
            assert_eq!(read, [vec![7; 200], vec![], b"fin".to_vec()], "{cut}");
        }
        assert_eq!(Reader::default().read(&[0xff; 10]), Err(Damaged));
        assert_eq!(Reader::default().read(&[0xff, 0xff, 0xff, 1]), Err(Damaged));
    }
}
