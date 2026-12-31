//! Les codes à six chiffres d'une application d'authentification (RFC 6238).

use std::fmt;

use ring::hmac;

/// Un code change toutes les trente secondes.
const STEP_S: i64 = 30;
/// La taille que la RFC 4226 recommande.
const SECRET: usize = 20;
/// La seule variante que toutes les applications connaissent. SHA-1 y reste sûr :
/// ses faiblesses touchent les collisions, pas ce calcul.
const ALGORITHM: hmac::Algorithm = hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Ce que le serveur et le téléphone partagent. Il ne s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(Vec<u8>);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

impl Secret {
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut bytes = vec![0; SECRET];
        getrandom::fill(&mut bytes)?;
        Ok(Self(bytes))
    }

    /// Un secret déjà enregistré.
    pub fn known(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Le secret à recopier à la main dans l'application.
    pub fn text(&self) -> String {
        let bits: Vec<u8> = self.0.iter().flat_map(|byte| (0..8).rev().map(move |at| byte >> at & 1)).collect();
        let letter = |five: &[u8]| {
            let value = (0..5).fold(0, |value, at| value << 1 | five.get(at).copied().unwrap_or(0));
            char::from(BASE32[usize::from(value)])
        };
        bits.chunks(5).map(letter).collect()
    }

    /// L'adresse que l'application lit dans le code QR.
    pub fn uri(&self, name: &str) -> String {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte);
        let name: String = name
            .bytes()
            .map(|byte| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") })
            .collect();
        format!("otpauth://totp/Genkano:{name}?secret={}&issuer=Genkano", self.text())
    }

    fn code(&self, step: i64) -> u32 {
        let tag = hmac::sign(&hmac::Key::new(ALGORITHM, &self.0), &step.to_be_bytes());
        let tag = tag.as_ref();
        let at = usize::from(tag[tag.len() - 1] & 15);
        let value = tag[at..at + 4].iter().fold(0, |value, byte| value << 8 | u32::from(*byte));
        (value & 0x7fff_ffff) % 1_000_000
    }

    /// Le moment de ce code, s'il est bon et plus récent que le dernier utilisé :
    /// un code vu par-dessus l'épaule ne sert pas deux fois. L'horloge du
    /// téléphone peut avoir trente secondes d'écart.
    pub fn check(&self, written: &str, now_s: i64, last: i64) -> Option<i64> {
        let digits: String = written.chars().filter(|c| !c.is_whitespace()).collect();
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let code: u32 = digits.parse().ok()?;
        let now = now_s.div_euclid(STEP_S);
        (now - 1..=now + 1).find(|step| *step > last && self.code(*step) == code)
    }
}

#[cfg(test)]
impl Secret {
    /// Le code affiché par le téléphone à ce moment.
    pub fn shown(&self, now_s: i64) -> String {
        format!("{:06}", self.code(now_s.div_euclid(STEP_S)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> Secret {
        Secret::known(b"12345678901234567890".to_vec())
    }

    /// Les exemples de la RFC 6238, réduits à six chiffres.
    #[test]
    fn the_codes_are_those_of_the_standard() {
        for (at, code) in [(59, "287082"), (1_111_111_109, "081804"), (2_000_000_000, "279037")] {
            assert_eq!(secret().shown(at), code);
        }
        assert_eq!(secret().text(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
    }

    #[test]
    fn a_code_serves_once_and_for_a_short_time() {
        let step = secret().check("287 082", 59, 0).unwrap();
        assert_eq!(secret().check("287082", 59, step), None);
        assert!(secret().check("287082", 59 + 30, 0).is_some());
        assert_eq!(secret().check("287082", 59 + 60, 0), None);
        for wrong in ["", "287083", "28708", "+87082", "2870820"] {
            assert_eq!(secret().check(wrong, 59, 0), None, "{wrong}");
        }
    }

    #[test]
    fn a_phone_reads_the_name() {
        let uri = secret().uri("Zoé & moi");
        assert!(uri.starts_with("otpauth://totp/Genkano:Zo%C3%A9%20%26%20moi?secret=GEZD"), "{uri}");
        assert_eq!(format!("{:?}", secret()), "Secret(…)");
    }
}
