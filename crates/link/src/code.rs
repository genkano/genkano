use std::fmt;

use crate::RequestError;

/// Le code d'association d'un appareil. Il ouvre l'appareil à qui le connaît :
/// il n'est jamais affiché.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

impl Code {
    /// Lit un code tel qu'il est écrit sur l'appareil : 11 ou 21 chiffres, avec
    /// ou sans séparateurs, ou le texte `MT:` d'un code QR.
    pub fn new(text: &str) -> Result<Self, RequestError> {
        let text = text.trim();
        if let Some(payload) = text.strip_prefix("MT:") {
            let allowed = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.');
            let valid = (19..=256).contains(&payload.len()) && payload.bytes().all(allowed);
            return if valid { Ok(Self(text.into())) } else { Err(RequestError::InvalidCode) };
        }
        let digits: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        let valid = matches!(digits.len(), 11 | 21) && digits.bytes().all(|byte| byte.is_ascii_digit());
        if valid { Ok(Self(digits)) } else { Err(RequestError::InvalidCode) }
    }

    /// Le code, sans séparateurs. Il ne doit aller qu'au serveur Matter.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(…)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Request;

    #[test]
    fn codes_are_read_as_written_on_devices() {
        for code in
            ["34970112332", "3497-011-2332", " 3497 011 2332 ", "MT:Y.K9042C00KA0648G00", "749701123365521327694"]
        {
            assert!(Code::new(code).is_ok(), "{code}");
        }
        for code in ["", "3497011233", "3497011233a", "MT:", "MT:y.k9042c00ka0648g00", "http://exemple.fr/12345"] {
            assert_eq!(Code::new(code), Err(RequestError::InvalidCode), "{code}");
        }
        assert_eq!(Code::new("3497-011-2332").unwrap().as_str(), "34970112332");
    }

    #[test]
    fn a_code_is_never_shown() {
        let request = Request::Add(Code::new("34970112332").unwrap());
        assert!(!format!("{request:?}").contains("3497"));
    }
}
