//! Le peu qu'il faut lire d'un certificat : sa clé publique RSA.

/// `rsaEncryption`, 1.2.840.113549.1.1.1.
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const INTEGER: u8 = 0x02;
const BITS: u8 = 0x03;
const NAME: u8 = 0x06;
const SEQUENCE: u8 = 0x30;
/// Le numéro de version, absent des plus anciens certificats.
const VERSION: u8 = 0xa0;

/// Une clé publique RSA. Les nombres n'ont pas de zéro au début.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PublicKey<'a> {
    pub(crate) modulus: &'a [u8],
    pub(crate) exponent: &'a [u8],
}

/// Sépare le premier élément : son genre, son contenu et la suite.
fn split(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&[kind, length], rest) = bytes.split_first_chunk()?;
    let (length, rest) = if length < 0x80 {
        (usize::from(length), rest)
    } else {
        let (digits, rest) =
            rest.split_at_checked(usize::from(length & 0x7f)).filter(|(digits, _)| digits.len() <= 3)?;
        (digits.iter().fold(0, |length, digit| length << 8 | usize::from(*digit)), rest)
    };
    let (content, rest) = rest.split_at_checked(length)?;
    Some((kind, content, rest))
}

/// Le contenu d'un élément de ce genre, et la suite.
fn take(bytes: &[u8], expected: u8) -> Option<(&[u8], &[u8])> {
    split(bytes).filter(|(kind, ..)| *kind == expected).map(|(_, content, rest)| (content, rest))
}

fn number(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (digits, rest) = take(bytes, INTEGER)?;
    let zeros = digits.iter().take_while(|digit| **digit == 0).count();
    Some((&digits[zeros..], rest))
}

impl<'a> PublicKey<'a> {
    /// Lit un certificat en DER. `None` s'il est illisible ou n'a pas de clé RSA.
    pub(crate) fn read(certificate: &'a [u8]) -> Option<Self> {
        let (whole, _) = take(certificate, SEQUENCE)?;
        let (mut rest, _) = take(whole, SEQUENCE)?;
        if let Some((_, after)) = take(rest, VERSION) {
            rest = after;
        }
        (_, rest) = take(rest, INTEGER)?;
        // La signature, l'auteur, les dates et le nom.
        for _ in 0..4 {
            (_, rest) = take(rest, SEQUENCE)?;
        }
        let (key, _) = take(rest, SEQUENCE)?;
        let (algorithm, rest) = take(key, SEQUENCE)?;
        if take(algorithm, NAME)?.0 != RSA {
            return None;
        }
        let (unused, key) = take(rest, BITS)?.0.split_first()?;
        let (numbers, _) = take(key, SEQUENCE).filter(|_| *unused == 0)?;
        let (modulus, rest) = number(numbers)?;
        let (exponent, _) = number(rest)?;
        Some(Self { modulus, exponent })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Deux certificats faits par OpenSSL, avec une clé de 2048 bits.
    pub(crate) const CLIENT: &[u8] = include_bytes!("../tests/client.der");
    pub(crate) const TELEVISION: &[u8] = include_bytes!("../tests/television.der");

    #[test]
    fn a_public_key_is_found() {
        for certificate in [CLIENT, TELEVISION] {
            let key = PublicKey::read(certificate).unwrap();
            assert_eq!((key.modulus.len(), key.exponent), (256, &[1, 0, 1][..]));
            assert_ne!(key.modulus[0], 0);
        }
    }

    #[test]
    fn damaged_certificates_are_refused() {
        for length in 0..TELEVISION.len() {
            assert_eq!(PublicKey::read(&TELEVISION[..length]), None);
        }
        assert_eq!(PublicKey::read(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]), None);
        for at in 0..TELEVISION.len() {
            let mut damaged = TELEVISION.to_vec();
            damaged[at] ^= 0xff;
            let _ = PublicKey::read(&damaged);
        }
    }
}
