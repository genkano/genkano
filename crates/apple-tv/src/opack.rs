//! L'écriture des valeurs que les appareils Apple échangent entre eux.

/// Une liste dans une liste, et ainsi de suite.
const DEEPEST: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Int(u64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Map(Vec<(Value, Value)>),
}

/// Les octets reçus ne sont pas une valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unreadable;

impl From<u64> for Value {
    fn from(value: u64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

impl From<Vec<u8>> for Value {
    fn from(value: Vec<u8>) -> Self {
        Self::Bytes(value)
    }
}

/// Une table dont les clés sont des textes.
pub(crate) fn map<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Map(entries.into_iter().map(|(key, value)| (key.into(), value)).collect())
}

impl Value {
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        let Self::Map(entries) = self else { return None };
        entries.iter().find(|(key, _)| matches!(key, Self::Text(key) if key == name)).map(|(_, value)| value)
    }

    pub(crate) fn int(&self) -> Option<u64> {
        if let Self::Int(value) = self { Some(*value) } else { None }
    }

    pub(crate) fn text(&self) -> Option<&str> {
        if let Self::Text(value) = self { Some(value) } else { None }
    }

    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        if let Self::Bytes(value) = self { Some(value) } else { None }
    }

    /// Un nombre, entier ou non.
    pub(crate) fn number(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => u32::try_from(*value).ok().map(f64::from),
            _ => None,
        }
    }

    pub(crate) fn written(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Null => out.push(0x04),
            Self::Bool(value) => out.push(if *value { 0x01 } else { 0x02 }),
            Self::Int(value) => match *value {
                small @ 0..0x28 => out.push(small as u8 + 0x08),
                value => {
                    let (kind, size) = match width(value) {
                        1 => (0x30, 1),
                        2 => (0x31, 2),
                        3 | 4 => (0x32, 4),
                        _ => (0x33, 8),
                    };
                    out.push(kind);
                    out.extend(&value.to_le_bytes()[..size]);
                }
            },
            Self::Float(value) => {
                out.push(0x36);
                out.extend(value.to_le_bytes());
            }
            Self::Text(text) => {
                // La taille s'écrit sur un, deux, trois ou quatre octets.
                sized(out, text.as_bytes(), 0x40, [0x61, 0x62, 0x63, 0x64], [1, 2, 3, 4]);
            }
            Self::Bytes(bytes) => sized(out, bytes, 0x70, [0x91, 0x92, 0x93, 0x93], [1, 2, 4, 4]),
            Self::List(values) => {
                opening(out, 0xd0, values.len());
                values.iter().for_each(|value| value.write(out));
                closing(out, values.len());
            }
            Self::Map(entries) => {
                opening(out, 0xe0, entries.len());
                for (key, value) in entries {
                    key.write(out);
                    value.write(out);
                }
                closing(out, entries.len());
            }
        }
    }

    /// Lit une valeur. Ce qui la suit est ignoré.
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, Unreadable> {
        Reader { rest: bytes, seen: Vec::new() }.value(DEEPEST)
    }
}

/// Les octets qu'il faut pour écrire ce nombre, au moins un.
fn width(value: u64) -> usize {
    value.max(1).ilog2() as usize / 8 + 1
}

fn sized(out: &mut Vec<u8>, bytes: &[u8], short: u8, kinds: [u8; 4], sizes: [usize; 4]) {
    let length = bytes.len();
    if length <= 0x20 {
        out.push(short + length as u8);
    } else {
        let at = width(length as u64).min(4) - 1;
        out.push(kinds[at]);
        out.extend(&(length as u64).to_le_bytes()[..sizes[at]]);
    }
    out.extend(bytes);
}

fn opening(out: &mut Vec<u8>, kind: u8, length: usize) {
    out.push(kind + length.min(0xf) as u8);
}

fn closing(out: &mut Vec<u8>, length: usize) {
    if length >= 0xf {
        out.push(0x03);
    }
}

struct Reader<'a> {
    rest: &'a [u8],
    /// Les valeurs déjà lues : la suite y renvoie au lieu de les répéter.
    seen: Vec<Value>,
}

impl Reader<'_> {
    fn take(&mut self, length: usize) -> Result<&[u8], Unreadable> {
        let (taken, rest) = self.rest.split_at_checked(length).ok_or(Unreadable)?;
        self.rest = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Unreadable> {
        Ok(self.take(1)?[0])
    }

    /// Un entier petit-boutiste. Ce qui dépasse 64 bits est ignoré.
    fn int(&mut self, size: usize) -> Result<u64, Unreadable> {
        let bytes = self.take(size)?;
        Ok(bytes.iter().take(8).rev().fold(0, |value, &byte| (value << 8) | u64::from(byte)))
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Unreadable> {
        self.take(N)?.try_into().map_err(|_| Unreadable)
    }

    fn text(&mut self, length: usize) -> Result<Value, Unreadable> {
        let text = std::str::from_utf8(self.take(length)?).map_err(|_| Unreadable)?;
        Ok(Value::Text(text.into()))
    }

    fn bytes(&mut self, length: usize) -> Result<Value, Unreadable> {
        Ok(Value::Bytes(self.take(length)?.to_vec()))
    }

    fn length(&mut self, size: usize) -> Result<usize, Unreadable> {
        usize::try_from(self.int(size)?).map_err(|_| Unreadable)
    }

    fn value(&mut self, deeper: usize) -> Result<Value, Unreadable> {
        let deeper = deeper.checked_sub(1).ok_or(Unreadable)?;
        let kind = self.byte()?;
        let value = match kind {
            0x01 => return Ok(Value::Bool(true)),
            0x02 => return Ok(Value::Bool(false)),
            0x04 => return Ok(Value::Null),
            0x08..=0x2f => return Ok(Value::Int(u64::from(kind) - 8)),
            // Un identifiant, puis une date : Genkano n'en tire rien.
            0x05 => self.bytes(16)?,
            0x06 => self.bytes(8)?,
            0x30..=0x34 => Value::Int(self.int(1 << (kind & 0xf))?),
            0x35 => Value::Float(f32::from_le_bytes(self.array()?).into()),
            0x36 => Value::Float(f64::from_le_bytes(self.array()?)),
            0x40..=0x60 => self.text(usize::from(kind) - 0x40)?,
            0x61..=0x64 => {
                let length = self.length(usize::from(kind & 0xf))?;
                self.text(length)?
            }
            0x70..=0x90 => self.bytes(usize::from(kind) - 0x70)?,
            0x91..=0x94 => {
                let length = self.length(1 << ((kind & 0xf) - 1))?;
                self.bytes(length)?
            }
            0xa0..=0xc0 => return self.again(usize::from(kind) - 0xa0),
            0xc1..=0xc4 => {
                let at = self.length(usize::from(kind) - 0xc0)?;
                return self.again(at);
            }
            0xd0..=0xdf => {
                let mut values = Vec::new();
                while self.more(kind, values.len())? {
                    values.push(self.value(deeper)?);
                }
                return Ok(Value::List(values));
            }
            0xe0..=0xef => {
                let mut entries = Vec::new();
                while self.more(kind, entries.len())? {
                    entries.push((self.value(deeper)?, self.value(deeper)?));
                }
                return Ok(Value::Map(entries));
            }
            _ => return Err(Unreadable),
        };
        if !self.seen.contains(&value) {
            self.seen.push(value.clone());
        }
        Ok(value)
    }

    fn again(&self, at: usize) -> Result<Value, Unreadable> {
        self.seen.get(at).cloned().ok_or(Unreadable)
    }

    /// Une autre valeur suit dans cette liste. Une longue liste n'annonce pas sa
    /// taille : elle se ferme.
    fn more(&mut self, kind: u8, read: usize) -> Result<bool, Unreadable> {
        let count = usize::from(kind & 0xf);
        if count < 0xf {
            return Ok(read < count);
        }
        let end = *self.rest.first().ok_or(Unreadable)? == 0x03;
        if end {
            self.byte()?;
        }
        Ok(!end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_written() {
        let long = Value::List((0..20).map(Value::Int).collect());
        let all = Value::List(vec![
            Value::Null,
            Value::Bool(true),
            Value::Bool(false),
            Value::Float(0.35),
            long,
            map([("_i", "_systemInfo".into()), ("_x", 7.into())]),
        ]);
        assert_eq!(Value::read(&all.written()), Ok(all));
        for value in [0, 0x27, 0x28, 0xff, 0x100, 0xffff, 0x1_0000, 0xffff_ffff, 0x1_0000_0000, u64::MAX] {
            assert_eq!(Value::read(&Value::Int(value).written()), Ok(Value::Int(value)));
        }
        for length in [0, 1, 0x20, 0x21, 0xff, 0x100, 0xffff, 0x1_0000] {
            let text = Value::Text("a".repeat(length));
            assert_eq!(Value::read(&text.written()), Ok(text));
            let bytes = Value::Bytes(vec![7; length]);
            assert_eq!(Value::read(&bytes.written()), Ok(bytes));
        }
    }

    #[test]
    fn a_repeated_value_is_found_again() {
        // `{"a": False, "b": "test", "c": "test"}`, écrit par une autre bibliothèque.
        let bytes = b"\xe3\x41a\x02\x41b\x44test\x41c\xa2";
        let read = Value::read(bytes).unwrap();
        assert_eq!(read, map([("a", Value::Bool(false)), ("b", "test".into()), ("c", "test".into())]));
        assert_eq!(read.get("c").and_then(Value::text), Some("test"));
        assert_eq!(Value::read(b"\xa0"), Err(Unreadable));
    }

    #[test]
    fn nonsense_is_refused() {
        for bytes in [&b""[..], b"\x00", b"\x41", b"\x42\xff\xff", b"\xd1", b"\xdf\x01", b"\x94\xff", &[0xd1; 99]] {
            assert_eq!(Value::read(bytes), Err(Unreadable), "{bytes:?}");
        }
    }
}
