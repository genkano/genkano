//! Le chiffrement et la signature de chaque demande, comme la bibliothèque de Tuya.

use std::fmt;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Key, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::Sha256;

use crate::account::Request;
use crate::controller::{self, Method};
use crate::{API, CLIENT};

const NONCE: usize = 12;

/// Ce qui ouvre un compte. Il ne s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Session {
    /// Le serveur de la région du compte.
    pub(crate) door: String,
    pub(crate) access: String,
    pub(crate) refresh: String,
    pub(crate) until_ms: u64,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(…)")
    }
}

/// Les clés d'une seule demande.
pub(crate) struct Seal {
    id: String,
    /// Ce qui signe.
    sign: String,
    /// Ce qui chiffre.
    key: Aes128Gcm,
}

pub(crate) fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn signed(key: &str, text: &str) -> Option<String> {
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key.as_bytes()).ok()?;
    mac.update(text.as_bytes());
    Some(hex(&mac.finalize().into_bytes()))
}

impl Seal {
    /// Rend `None` si le système ne donne pas de hasard.
    pub(crate) fn new(refresh: &str) -> Option<Self> {
        let all = hex(&random::<16>()?);
        // Écrit comme un UUID.
        Self::with(format!("{}-{}-4{}-a{}-{}", &all[..8], &all[8..12], &all[13..16], &all[17..20], &all[20..]), refresh)
    }

    pub(crate) fn with(id: String, refresh: &str) -> Option<Self> {
        let sign = hex(&Md5::digest(format!("{id}{refresh}")));
        // Les seize premiers signes du texte, et non ses octets.
        let secret: [u8; 16] = signed(&id, &sign)?.as_bytes()[..16].try_into().ok()?;
        let key = Aes128Gcm::new(&Key::<Aes128Gcm>::from(secret));
        Some(Self { id, sign, key })
    }

    fn sealed(&self, text: &Value) -> Option<String> {
        let nonce = random::<NONCE>()?;
        let bytes = self.key.encrypt(&Nonce::from(nonce), text.to_string().as_bytes()).ok()?;
        Some(STANDARD.encode(nonce) + &STANDARD.encode(bytes))
    }

    /// La réponse que donnerait le service.
    #[cfg(test)]
    pub(crate) fn sealed_for_test(&self, text: &Value) -> Option<String> {
        self.sealed(text)
    }

    pub(crate) fn opened(&self, sealed: &str) -> Option<Value> {
        let bytes = STANDARD.decode(sealed).ok()?;
        let (nonce, text) = bytes.split_first_chunk::<NONCE>()?;
        let text = self.key.decrypt(&Nonce::from(*nonce), text).ok()?;
        Some(serde_json::from_slice(&text).unwrap_or_else(|_| String::from_utf8_lossy(&text).into()))
    }

    /// La demande chiffrée et signée, vers la région du compte.
    pub(crate) fn request(&self, session: &Session, asked: &controller::Request, now_ms: u64) -> Option<Request> {
        let path = asked.url.strip_prefix(API)?;
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        // Rien dans ces valeurs n'a besoin d'être échappé.
        let query = query.split('&').filter_map(|pair| pair.split_once('='));
        let query: Map<_, _> = query.map(|(name, value)| (name.to_owned(), value.into())).collect();
        let query = if query.is_empty() { String::new() } else { self.sealed(&Value::Object(query))? };
        let body = if asked.body.is_empty() {
            String::new()
        } else {
            self.sealed(&serde_json::from_slice(&asked.body).ok()?)?
        };
        let time = now_ms.to_string();
        let said = [("X-appKey", CLIENT), ("X-requestId", &self.id), ("X-time", &time), ("X-token", &session.access)];
        let list = said.map(|(name, value)| format!("{name}={value}")).join("||");
        let sign = signed(&self.sign, &format!("{list}{query}{body}"))?;
        let mut headers: Vec<_> = said.map(|(name, value)| (name.to_owned(), value.to_owned())).into();
        headers.extend([("X-sid".into(), String::new()), ("X-sign".into(), sign)]);
        let mut bytes = Vec::new();
        if !body.is_empty() {
            headers.push(("Content-Type".into(), "application/json".into()));
            bytes = json!({"encdata": body}).to_string().into_bytes();
        }
        let query = if query.is_empty() { query } else { format!("?encdata={}", escaped(&query)) };
        let url = format!("{}{path}{query}", session.door);
        Some(Request { post: asked.method == Method::Post, url, headers, body: bytes })
    }
}

/// Un texte en base 64 dans une adresse.
fn escaped(text: &str) -> String {
    text.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    /// Les valeurs attendues viennent de la bibliothèque de Tuya.
    #[test]
    fn requests_are_sealed_like_the_library_of_tuya() {
        let seal = Seal::with(ID.into(), "durable").unwrap();
        assert_eq!(seal.sign, "0c6e72bda3e09ddd519195c9c64896cf");
        let sealed = "QUJDREVGR0hKS01OLyTf6rDjYmS1dKh4zZw3Jcpf2tK2QKJzuotadlkPeQ==";
        assert_eq!(seal.opened(sealed), Some(json!({"homeId": "77"})));
        let text = format!("X-appKey=moi||X-requestId={ID}||X-time=1700000000000||X-token=court{sealed}");
        let expected = "3e773414e449d4ac8b415315db70cbb005b1deaec6c1d54e5af2c3f25fb5dd07";
        assert_eq!(signed(&seal.sign, &text).unwrap(), expected);
        assert!(Seal::with(ID.into(), "autre").unwrap().opened(sealed).is_none());
        assert!(seal.opened("").is_none());
    }

    #[test]
    fn a_request_goes_to_the_region_without_its_content() {
        let session = Session {
            door: "https://apigw.tuyaus.com".into(),
            access: "court".into(),
            refresh: "durable".into(),
            until_ms: 0,
        };
        assert_eq!(format!("{session:?}"), "Session(…)");
        let asked = controller::Request {
            method: Method::Post,
            url: format!("{API}/v1/appareils?homeId=77"),
            body: b"{\"a\":1}".to_vec(),
        };
        let seal = Seal::new(&session.refresh).unwrap();
        assert_eq!(seal.id.len(), ID.len());
        let sent = seal.request(&session, &asked, 5).unwrap();
        let query = sent.url.strip_prefix("https://apigw.tuyaus.com/v1/appareils?encdata=").unwrap();
        let query = query.replace("%2B", "+").replace("%2F", "/").replace("%3D", "=");
        assert_eq!(seal.opened(&query), Some(json!({"homeId": "77"})));
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!(seal.opened(body["encdata"].as_str().unwrap()), Some(json!({"a": 1})));
        assert!(sent.headers.contains(&("X-token".into(), "court".into())));
    }
}
