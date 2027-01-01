//! Les clés et le chiffrement de l'association et des connexions.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use sha2::Sha512;

pub(crate) type Key = [u8; 32];

/// Des octets imprévisibles, ou rien si le système n'en donne pas.
pub(crate) fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

/// Tire une clé d'un secret partagé.
pub(crate) fn derived(salt: &str, info: &str, secret: &[u8]) -> Option<Key> {
    let mut key = [0; 32];
    Hkdf::<Sha512>::new(Some(salt.as_bytes()), secret).expand(info.as_bytes(), &mut key).ok()?;
    Some(key)
}

/// Le numéro unique d'une étape de l'association.
pub(crate) fn step(name: &[u8; 8]) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(name);
    nonce
}

/// Le numéro unique d'un message d'une connexion.
pub(crate) fn turn(count: u64) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&count.to_le_bytes());
    nonce
}

pub(crate) fn sealed(key: &Key, nonce: [u8; 12], msg: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    ChaCha20Poly1305::new(&(*key).into()).encrypt(&Nonce::from(nonce), Payload { msg, aad }).ok()
}

/// Rend `None` si le message n'a pas été écrit avec cette clé.
pub(crate) fn opened(key: &Key, nonce: [u8; 12], msg: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    ChaCha20Poly1305::new(&(*key).into()).decrypt(&Nonce::from(nonce), Payload { msg, aad }).ok()
}
