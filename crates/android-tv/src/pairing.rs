//! L'association, une seule fois : le téléviseur affiche un code qui prouve aux
//! deux côtés que personne ne s'est glissé entre eux.

use genkano_link::ShownCode;
use genkano_link::wire::Writer;
use sha2::{Digest, Sha256};

use crate::certificate::PublicKey;
use crate::frame::{field, written};

/// Le port où un téléviseur accepte une nouvelle télécommande.
pub const PORT: u16 = 6467;

const VERSION: u32 = 2;
const DONE: u64 = 200;
const WRONG_SECRET: u64 = 402;
/// Un code de six chiffres hexadécimaux, donné par la personne.
const HEXADECIMAL: u32 = 3;
const SYMBOLS: u32 = 6;
const INPUT: u32 = 1;

/// Ce que le téléviseur répond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heard {
    /// L'échange continue avec ce message.
    Reply(Vec<u8>),
    /// Le code est à l'écran.
    Shown,
    /// Le téléviseur a accepté le code.
    Accepted,
    /// Le code n'était pas le bon.
    WrongCode,
    /// Le téléviseur refuse, ou autre chose répond.
    Refused,
}

fn message(field: u32, content: &[u8]) -> Vec<u8> {
    written(&Writer::default().number(1, VERSION).number(2, DONE).bytes(field, content).done())
}

/// Demande au téléviseur d'afficher un code.
pub(crate) fn hello() -> Vec<u8> {
    message(10, &Writer::default().text(1, "atvremote").text(2, "Genkano").done())
}

/// Lit une réponse du téléviseur.
pub(crate) fn heard(bytes: &[u8]) -> Heard {
    let encoding = Writer::default().number(1, HEXADECIMAL).number(2, SYMBOLS).done();
    let has = |wanted| field(bytes, wanted).is_some();
    match field(bytes, 2).map(|status| status.number()) {
        Some(DONE) => {}
        Some(WRONG_SECRET) => return Heard::WrongCode,
        _ => return Heard::Refused,
    }
    if has(11) {
        Heard::Reply(message(20, &Writer::default().bytes(1, &encoding).number(3, INPUT).done()))
    } else if has(20) {
        Heard::Reply(message(30, &Writer::default().bytes(1, &encoding).number(2, INPUT).done()))
    } else if has(31) {
        Heard::Shown
    } else if has(41) {
        Heard::Accepted
    } else {
        Heard::Refused
    }
}

/// Prouve au téléviseur que la personne voit son écran. `None` si le code n'est
/// pas celui de cette association : ses deux premiers chiffres le disent.
pub(crate) fn secret(code: &ShownCode, own: &[u8], television: &[u8]) -> Option<Vec<u8>> {
    let digits = code.as_str();
    if digits.len() != 6 {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    let (check, rest) = (byte(0)?, [byte(2)?, byte(4)?]);
    let mut hash = Sha256::new();
    for certificate in [own, television] {
        let PublicKey { modulus, exponent } = PublicKey::read(certificate)?;
        hash.update(modulus);
        hash.update(exponent);
    }
    hash.update(rest);
    let secret = hash.finalize();
    (secret[0] == check).then(|| message(40, &Writer::default().bytes(1, &secret).done()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::certificate::tests::{CLIENT, TELEVISION};

    #[test]
    fn the_code_proves_both_certificates() {
        let code = |text: &str| ShownCode::new(text).unwrap();
        // Calculé à part, avec Python, sur les mêmes certificats.
        let expected = "298ef09353c98daf6c6d3dfc3f6de0a417a8ac8ac48757094b82b07617f3b6ba";
        let written = secret(&code(&format!("{}4af1", &expected[..2])), CLIENT, TELEVISION).unwrap();
        let hex: String = written[written.len() - 32..].iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, expected);
        assert_eq!(secret(&code(&format!("{}4af1", &expected[..2])), TELEVISION, CLIENT), None);
        for wrong in ["004af1", "4af1", "zz4af1", "+14af1", "1234567"] {
            assert_eq!(ShownCode::new(wrong).ok().and_then(|code| secret(&code, CLIENT, TELEVISION)), None, "{wrong}");
        }
    }

    #[test]
    fn a_refusal_is_understood() {
        let status = |status: u32| Writer::default().number(1, VERSION).number(2, status).done();
        assert_eq!(heard(&status(402)), Heard::WrongCode);
        assert_eq!(heard(&status(400)), Heard::Refused);
        assert_eq!(heard(&status(200)), Heard::Refused);
        assert_eq!(heard(b"HTTP/1.1"), Heard::Refused);
    }
}
