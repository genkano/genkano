//! La signature d'une extension, dans une dernière section du programme.
//!
//! Elle couvre tout ce qui la précède, fiche comprise. Une clé Ed25519 ne dit
//! pas qui est l'auteur, mais prouve que deux versions viennent du même.

use std::fmt::{self, Write};

use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Serialize, Serializer};

const SECTION: &str = "rusty-home:signature";
const KEY: usize = 32;
const SIGNATURE: usize = 64;
/// Distingue cette signature de toute autre faite avec la même clé.
const PURPOSE: &[u8] = b"rusty-home:extension:1\0";

/// L'auteur d'une extension signée, connu par sa clé publique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Author([u8; KEY]);

/// L'empreinte de la clé, à comparer avec celle que l'auteur publie.
impl fmt::Display for Author {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, pair) in digest(&SHA256, &self.0).as_ref().chunks(2).take(5).enumerate() {
            if index > 0 {
                f.write_char(' ')?;
            }
            for byte in pair {
                write!(f, "{byte:02x}")?;
            }
        }
        Ok(())
    }
}

impl Serialize for Author {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// La signature n'est pas celle de ce programme.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Altered;

/// Le début de la section : son genre, sa taille, puis son nom. La taille tient
/// dans un octet, donc une signature a une seule écriture possible.
fn opening() -> Vec<u8> {
    let mut opening = vec![0, (1 + SECTION.len() + KEY + SIGNATURE) as u8, SECTION.len() as u8];
    opening.extend(SECTION.as_bytes());
    opening
}

/// Une clé publique et la signature faite avec sa clé secrète.
type Seal<'a> = (&'a [u8; KEY], &'a [u8; SIGNATURE]);

/// Sépare le programme de sa signature, s'il en a une.
fn split(program: &[u8]) -> (&[u8], Option<Seal<'_>>) {
    let signed = || {
        let (rest, signature) = program.split_last_chunk::<SIGNATURE>()?;
        let (rest, key) = rest.split_last_chunk::<KEY>()?;
        Some((rest.strip_suffix(opening().as_slice())?, (key, signature)))
    };
    signed().map_or((program, None), |(content, signature)| (content, Some(signature)))
}

fn message(content: &[u8]) -> Vec<u8> {
    [PURPOSE, content].concat()
}

/// L'auteur du programme, ou rien s'il n'est pas signé.
pub(crate) fn author(program: &[u8]) -> Result<Option<Author>, Altered> {
    let (content, Some((key, signature))) = split(program) else { return Ok(None) };
    UnparsedPublicKey::new(&ED25519, key).verify(&message(content), signature).map_err(|_| Altered)?;
    Ok(Some(Author(*key)))
}

/// La clé secrète d'un auteur.
pub struct SigningKey(Ed25519KeyPair);

impl SigningKey {
    /// Crée une clé et rend ce qu'il faut garder secret, au format PKCS #8.
    pub fn generate() -> Option<Vec<u8>> {
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).ok().map(|written| written.as_ref().to_vec())
    }

    /// Relit une clé, ou rien si ce n'en est pas une.
    pub fn read(written: &[u8]) -> Option<Self> {
        Ed25519KeyPair::from_pkcs8(written).ok().map(Self)
    }

    /// L'auteur que cette clé désigne.
    pub fn author(&self) -> Option<Author> {
        self.0.public_key().as_ref().try_into().ok().map(Author)
    }

    /// Signe un programme. Une signature déjà présente est remplacée.
    pub fn sign(&self, program: &[u8]) -> Vec<u8> {
        let (content, _) = split(program);
        let signature = self.0.sign(&message(content));
        [content, &opening(), self.0.public_key().as_ref(), signature.as_ref()].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &[u8] = b"\0asm\x0d\0\x01\0";

    fn key() -> SigningKey {
        SigningKey::read(&SigningKey::generate().unwrap()).unwrap()
    }

    #[test]
    fn a_signature_names_its_author() {
        let (mine, other) = (key(), key());
        let signed = mine.sign(PROGRAM);
        assert_eq!(author(&signed), Ok(mine.author()));
        assert_ne!(mine.author(), other.author());
        assert_eq!(mine.author().unwrap().to_string().len(), 24);
        // Signer de nouveau remplace, et n'empile pas.
        assert_eq!(mine.sign(&signed), signed);
        assert_eq!(author(&other.sign(&signed)), Ok(other.author()));
        assert_eq!(author(PROGRAM), Ok(None));
    }

    #[test]
    fn the_section_is_valid_webassembly() {
        let signed = key().sign(PROGRAM);
        let parts: Result<Vec<_>, _> = wasmparser::Parser::new(0).parse_all(&signed).collect();
        let named = |part: &wasmparser::Payload<'_>| {
            matches!(part, wasmparser::Payload::CustomSection(section)
                if section.name() == SECTION && section.data().len() == KEY + SIGNATURE)
        };
        assert_eq!(parts.unwrap().iter().filter(|part| named(part)).count(), 1);
    }

    #[test]
    fn any_change_is_seen() {
        let signed = key().sign(PROGRAM);
        let covered = (0..PROGRAM.len()).chain(signed.len() - KEY - SIGNATURE..signed.len());
        for index in covered {
            let mut changed = signed.clone();
            changed[index] ^= 1;
            assert_eq!(author(&changed), Err(Altered), "{index}");
        }
        // Un ajout à la fin cache la signature : le programme n'a plus d'auteur.
        assert_eq!(author(&[&signed[..], b"\0"].concat()), Ok(None));
    }
}
