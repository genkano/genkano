//! Le peu de protobuf que des appareils utilisent.

/// La valeur d'un champ, telle qu'elle est écrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    /// Un entier, un booléen ou un choix.
    Number(u64),
    /// Une clé, ou un nombre à virgule.
    Fixed(u32),
    /// Un texte, des octets ou un message.
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    /// Un entier, ou zéro.
    pub fn number(self) -> u64 {
        if let Self::Number(number) = self { number } else { 0 }
    }

    /// Un booléen.
    pub fn is_true(self) -> bool {
        self.number() != 0
    }

    /// Quatre octets, ou zéro.
    pub fn fixed(self) -> u32 {
        if let Self::Fixed(bits) = self { bits } else { 0 }
    }

    /// Un nombre à virgule, ou zéro.
    pub fn float(self) -> f64 {
        f32::from_bits(self.fixed()).into()
    }

    /// Des octets, ou rien.
    pub fn bytes(self) -> &'a [u8] {
        if let Self::Bytes(bytes) = self { bytes } else { &[] }
    }

    /// Un texte. Des octets illisibles sont remplacés.
    pub fn text(self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

/// Lit un entier à longueur variable, et rend le reste. `None` s'il est coupé
/// ou trop long.
pub fn varint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut number = 0;
    for (at, byte) in bytes.iter().enumerate().take(10) {
        number |= u64::from(byte & 0x7f) << (7 * at);
        if byte & 0x80 == 0 {
            return Some((number, &bytes[at + 1..]));
        }
    }
    None
}

/// Tous les champs d'un message, ou `None` s'il est abîmé. Un champ absent vaut
/// zéro ou vide.
pub fn fields(mut bytes: &[u8]) -> Option<Vec<(u32, Value<'_>)>> {
    let mut fields = Vec::new();
    while !bytes.is_empty() {
        let (tag, rest) = varint(bytes)?;
        let (value, rest) = match tag & 7 {
            0 => varint(rest).map(|(number, rest)| (Value::Number(number), rest))?,
            // Huit octets : aucun appareil relié n'en envoie, une version future peut-être.
            1 => {
                bytes = rest.get(8..)?;
                continue;
            }
            2 => {
                let (length, rest) = varint(rest)?;
                let (content, rest) = rest.split_at_checked(usize::try_from(length).ok()?)?;
                (Value::Bytes(content), rest)
            }
            5 => {
                let (bits, rest) = rest.split_first_chunk()?;
                (Value::Fixed(u32::from_le_bytes(*bits)), rest)
            }
            _ => return None,
        };
        fields.push((u32::try_from(tag >> 3).ok()?, value));
        bytes = rest;
    }
    Some(fields)
}

/// Écrit un message. Un champ nul n'est pas écrit : c'est la règle de protobuf.
#[derive(Debug, Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    /// Ajoute un entier, un booléen ou un choix.
    #[must_use]
    pub fn number(mut self, field: u32, value: impl Into<u64>) -> Self {
        let value = value.into();
        if value != 0 {
            put_varint(&mut self.0, u64::from(field) << 3);
            put_varint(&mut self.0, value);
        }
        self
    }

    /// Ajoute un nombre même nul : d'anciens messages l'exigent.
    #[must_use]
    pub fn required(mut self, field: u32, value: impl Into<u64>) -> Self {
        put_varint(&mut self.0, u64::from(field) << 3);
        put_varint(&mut self.0, value.into());
        self
    }

    /// Ajoute des octets ou un message, même vides.
    #[must_use]
    pub fn bytes(mut self, field: u32, value: &[u8]) -> Self {
        put_varint(&mut self.0, u64::from(field) << 3 | 2);
        put_varint(&mut self.0, value.len() as u64);
        self.0.extend(value);
        self
    }

    /// Ajoute une clé.
    #[must_use]
    pub fn fixed(mut self, field: u32, value: u32) -> Self {
        put_varint(&mut self.0, u64::from(field) << 3 | 5);
        self.0.extend(value.to_le_bytes());
        self
    }

    /// Ajoute un nombre à virgule.
    #[must_use]
    pub fn float(self, field: u32, value: f64) -> Self {
        self.fixed(field, (value as f32).to_bits())
    }

    /// Ajoute un texte.
    #[must_use]
    pub fn text(mut self, field: u32, value: &str) -> Self {
        if !value.is_empty() {
            put_varint(&mut self.0, u64::from(field) << 3 | 2);
            put_varint(&mut self.0, value.len() as u64);
            self.0.extend(value.as_bytes());
        }
        self
    }

    /// Le message fini.
    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

/// Écrit un entier à longueur variable.
pub fn put_varint(bytes: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        bytes.push(number as u8 | 0x80);
        number >>= 7;
    }
    bytes.push(number as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let written =
            Writer::default().fixed(1, 0xdead_beef).number(2, 300_u32).float(3, 0.5).text(4, "é").number(5, 0_u32);
        let written = written.done();
        let read = fields(&written).unwrap();
        assert_eq!(read[0], (1, Value::Fixed(0xdead_beef)));
        assert_eq!(read[1].1.number(), 300);
        assert_eq!(read[2].1.float(), 0.5);
        assert_eq!(read[3].1.text(), "é");
        assert_eq!(read.len(), 4);
    }

    #[test]
    fn required_fields_are_written_empty() {
        let written = Writer::default().required(1, 0_u32).bytes(2, &[]).done();
        assert_eq!(fields(&written).unwrap(), [(1, Value::Number(0)), (2, Value::Bytes(&[]))]);
    }

    #[test]
    fn damaged_messages_are_refused() {
        let whole = Writer::default().text(1, "lampe").fixed(2, 1).number(3, u64::MAX).done();
        for length in 0..whole.len() {
            // Coupé entre deux champs, un message reste lisible.
            let _ = fields(&whole[..length]);
        }
        assert!(fields(&whole[..whole.len() - 1]).is_none());
        assert!(fields(&[0x0a, 0xff, 0xff, 0xff, 0xff, 0x0f]).is_none());
        assert!(fields(&[0x0b]).is_none());
        assert!(fields(&[0xff; 12]).is_none());
    }

    #[test]
    fn unknown_wide_fields_are_skipped() {
        let mut bytes = vec![1 << 3 | 1, 0, 0, 0, 0, 0, 0, 0, 0];
        bytes.extend(Writer::default().number(2, 7_u32).done());
        assert_eq!(fields(&bytes).unwrap(), [(2, Value::Number(7))]);
    }
}
