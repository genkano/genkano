//! L'association avec le code affiché, puis la reconnaissance à chaque connexion.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::crypto::{self, Key};
use crate::frame::Keys;
use crate::opack::{Value, map};
use crate::srp;
use crate::tlv::{self, Fields};

/// Ce que Genkano et l'Apple TV savent l'un de l'autre. La clé secrète ouvre
/// l'appareil : elle ne s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Credentials {
    /// Le nom sous lequel l'appareil connaît Genkano.
    pub(crate) id: String,
    #[serde(with = "hexadecimal")]
    secret: Key,
    device: String,
    #[serde(with = "hexadecimal")]
    device_key: Key,
}

/// Une clé, écrite en hexadécimal.
mod hexadecimal {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::crypto::Key;

    pub(super) fn serialize<S: Serializer>(key: &Key, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::hex(key))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Key, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits: Option<Vec<u8>> = text.chars().map(|c| c.to_digit(16).map(|digit| digit as u8)).collect();
        let bytes = digits.filter(|digits| digits.len() == 64);
        let bytes = bytes.map(|digits| digits.chunks(2).map(|pair| pair[0] * 16 + pair[1]).collect::<Vec<_>>());
        bytes.and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| D::Error::custom("clé illisible"))
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// L'association, ou la reconnaissance, s'arrête.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Ce n'est pas le code affiché.
    WrongCode,
    /// L'appareil refuse, pour une autre raison qu'il donne par un numéro.
    Refused(u8),
    /// L'appareil ne prouve pas qu'il est celui qui a été relié.
    Stranger,
    /// Ce n'est pas la réponse attendue.
    Nonsense,
}

/// Le numéro d'erreur d'un mauvais code, ou d'un Genkano inconnu.
pub(crate) const AUTHENTICATION: u8 = 2;

pub(crate) const FIELDS: &str = "_pd";

fn fields(value: &Value, step: u8) -> Result<Fields, Refusal> {
    let bytes = value.get(FIELDS).and_then(Value::bytes).ok_or(Refusal::Nonsense)?;
    let fields = Fields::read(bytes).ok_or(Refusal::Nonsense)?;
    match fields.get(tlv::ERROR) {
        Some([AUTHENTICATION]) => Err(Refusal::WrongCode),
        Some(error) => Err(Refusal::Refused(error.first().copied().unwrap_or_default())),
        None if fields.get(tlv::STEP) == Some(&[step]) => Ok(fields),
        None => Err(Refusal::Nonsense),
    }
}

fn required(fields: &Fields, tag: u8) -> Result<&[u8], Refusal> {
    fields.get(tag).ok_or(Refusal::Nonsense)
}

fn key(bytes: &[u8]) -> Result<Key, Refusal> {
    bytes.try_into().map_err(|_| Refusal::Nonsense)
}

/// Ces octets portent la signature de cet appareil.
pub(crate) fn signed(signer: &Key, message: &[u8], signature: &[u8]) -> Result<(), Refusal> {
    let signer = VerifyingKey::from_bytes(signer).map_err(|_| Refusal::Stranger)?;
    let signature = Signature::from_slice(signature).map_err(|_| Refusal::Stranger)?;
    signer.verify_strict(message, &signature).map_err(|_| Refusal::Stranger)
}

/// Un identifiant au hasard, écrit comme ceux des appareils Apple.
pub(crate) fn identifier() -> Option<String> {
    let mut bytes: [u8; 16] = crypto::random()?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let text = hex(&bytes);
    Some([&text[..8], &text[8..12], &text[12..16], &text[16..20], &text[20..]].join("-"))
}

/// Une association en cours.
pub(crate) enum Setup {
    /// Genkano demande à l'appareil d'afficher un code.
    Asked,
    /// Le code est à l'écran.
    Shown { salt: Vec<u8>, theirs: Vec<u8> },
    /// L'appareil vérifie le code.
    Proving(Box<srp::Proof>),
    /// Chacun donne sa clé durable.
    Trading { shared: [u8; 64], id: String, secret: Key },
}

pub(crate) enum SetupStep {
    Shown(Setup),
    Next(Setup, Value),
    /// C'est fait. L'appareil dit aussi son modèle.
    Joined(Credentials, Option<String>),
}

fn asking(fields: &[(u8, &[u8])]) -> Value {
    map([(FIELDS, tlv::written(fields).into()), ("_pwTy", 1.into())])
}

impl Setup {
    pub(crate) fn start() -> (Self, Value) {
        (Self::Asked, asking(&[(tlv::METHOD, &[0]), (tlv::STEP, &[1])]))
    }

    /// Prouve à l'appareil que Genkano connaît son code.
    pub(crate) fn code(&self, code: &str) -> Option<(Self, Value)> {
        let Self::Shown { salt, theirs } = self else { return None };
        let proof = srp::proof(code, salt, theirs, &crypto::random()?)?;
        let value = asking(&[(tlv::STEP, &[3]), (tlv::PUBLIC_KEY, &proof.public), (tlv::PROOF, &proof.proof)]);
        Some((Self::Proving(Box::new(proof)), value))
    }

    pub(crate) fn heard(self, value: &Value) -> Result<SetupStep, Refusal> {
        match self {
            Self::Asked => {
                let fields = fields(value, 2)?;
                let (salt, theirs) = (required(&fields, tlv::SALT)?, required(&fields, tlv::PUBLIC_KEY)?);
                Ok(SetupStep::Shown(Self::Shown { salt: salt.to_vec(), theirs: theirs.to_vec() }))
            }
            Self::Shown { .. } => Err(Refusal::Nonsense),
            Self::Proving(proof) => {
                let fields = fields(value, 4)?;
                if required(&fields, tlv::PROOF)? != proof.expected {
                    return Err(Refusal::Stranger);
                }
                trade(proof.key).ok_or(Refusal::Nonsense)
            }
            Self::Trading { shared, id, secret } => {
                let fields = fields(value, 6)?;
                let (device, device_key, model) = traded(&shared, &fields)?;
                Ok(SetupStep::Joined(Credentials { id, secret, device, device_key }, model))
            }
        }
    }
}

pub(crate) fn setup_key(shared: &[u8; 64]) -> Option<Key> {
    crypto::derived("Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info", shared)
}

/// Donne à l'appareil la clé durable de Genkano.
fn trade(shared: [u8; 64]) -> Option<SetupStep> {
    let (id, secret) = (identifier()?, crypto::random()?);
    let own = SigningKey::from_bytes(&secret);
    let public = own.verifying_key().to_bytes();
    let bound = crypto::derived("Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info", &shared)?;
    let signature = own.sign(&[&bound[..], id.as_bytes(), &public].concat()).to_bytes();
    let card = tlv::written(&[
        (tlv::IDENTIFIER, id.as_bytes()),
        (tlv::PUBLIC_KEY, &public),
        (tlv::SIGNATURE, &signature),
        (tlv::INFO, &map([("name", "Genkano".into())]).written()),
    ]);
    let sealed = crypto::sealed(&setup_key(&shared)?, crypto::step(b"PS-Msg05"), &card, &[])?;
    let value = asking(&[(tlv::STEP, &[5]), (tlv::ENCRYPTED, &sealed)]);
    Some(SetupStep::Next(Setup::Trading { shared, id, secret }, value))
}

/// Lit le nom, la clé durable et le modèle de l'appareil.
fn traded(shared: &[u8; 64], fields: &Fields) -> Result<(String, Key, Option<String>), Refusal> {
    let sealed = required(fields, tlv::ENCRYPTED)?;
    let card = setup_key(shared).and_then(|key| crypto::opened(&key, crypto::step(b"PS-Msg06"), sealed, &[]));
    let card = card.and_then(|card| Fields::read(&card)).ok_or(Refusal::Nonsense)?;
    let id = std::str::from_utf8(required(&card, tlv::IDENTIFIER)?).map_err(|_| Refusal::Nonsense)?;
    let public = key(required(&card, tlv::PUBLIC_KEY)?)?;
    let bound = crypto::derived("Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info", shared);
    let bound = bound.ok_or(Refusal::Nonsense)?;
    signed(&public, &[&bound[..], id.as_bytes(), &public].concat(), required(&card, tlv::SIGNATURE)?)?;
    let model = card.get(tlv::INFO).and_then(|info| Value::read(info).ok());
    let model = model.and_then(|info| info.get("model").and_then(Value::text).map(str::to_owned));
    Ok((id.to_owned(), public, model))
}

/// Une reconnaissance en cours.
pub(crate) enum Verify {
    Asked {
        secret: Key,
    },
    /// L'appareil est reconnu, et vérifie Genkano.
    Proving(Keys),
}

pub(crate) enum VerifyStep {
    Next(Verify, Value),
    Open(Keys),
}

impl Verify {
    /// Rend `None` si le système ne donne pas de hasard.
    pub(crate) fn start() -> Option<(Self, Value)> {
        let secret = crypto::random()?;
        let public = PublicKey::from(&StaticSecret::from(secret)).to_bytes();
        let value = tlv::written(&[(tlv::STEP, &[1]), (tlv::PUBLIC_KEY, &public)]);
        Some((Self::Asked { secret }, map([(FIELDS, value.into()), ("_auTy", 4.into())])))
    }

    pub(crate) fn heard(self, value: &Value, known: &Credentials) -> Result<VerifyStep, Refusal> {
        match self {
            Self::Asked { secret } => {
                let fields = fields(value, 2)?;
                let secret = StaticSecret::from(secret);
                let ours = PublicKey::from(&secret).to_bytes();
                let theirs = key(required(&fields, tlv::PUBLIC_KEY)?)?;
                let shared = secret.diffie_hellman(&PublicKey::from(theirs));
                if !shared.was_contributory() {
                    return Err(Refusal::Stranger);
                }
                let shared = shared.as_bytes();
                let derived = |salt, info| crypto::derived(salt, info, shared).ok_or(Refusal::Nonsense);
                let passing = derived("Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info")?;

                let card = required(&fields, tlv::ENCRYPTED)?;
                let card = crypto::opened(&passing, crypto::step(b"PV-Msg02"), card, &[]);
                let card = card.and_then(|card| Fields::read(&card)).ok_or(Refusal::Nonsense)?;
                let id = required(&card, tlv::IDENTIFIER)?;
                if id != known.device.as_bytes() {
                    return Err(Refusal::Stranger);
                }
                let message = [&theirs[..], id, &ours].concat();
                signed(&known.device_key, &message, required(&card, tlv::SIGNATURE)?)?;

                let message = [&ours[..], known.id.as_bytes(), &theirs].concat();
                let signature = SigningKey::from_bytes(&known.secret).sign(&message).to_bytes();
                let card = tlv::written(&[(tlv::IDENTIFIER, known.id.as_bytes()), (tlv::SIGNATURE, &signature)]);
                let sealed = crypto::sealed(&passing, crypto::step(b"PV-Msg03"), &card, &[]);
                let sealed = sealed.ok_or(Refusal::Nonsense)?;
                let value = tlv::written(&[(tlv::STEP, &[3]), (tlv::ENCRYPTED, &sealed)]);
                let keys =
                    Keys { ours: derived("", "ClientEncrypt-main")?, theirs: derived("", "ServerEncrypt-main")? };
                Ok(VerifyStep::Next(Self::Proving(keys), map([(FIELDS, value.into())])))
            }
            Self::Proving(keys) => fields(value, 4).map(|_| VerifyStep::Open(keys)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_device_cannot_pass_for_it() {
        let (verify, _) = Verify::start().unwrap();
        let known = Credentials { id: "a".into(), secret: [1; 32], device: "b".into(), device_key: [2; 32] };
        let hello = |fields: &[(u8, &[u8])]| map([(FIELDS, tlv::written(fields).into())]);
        // Cette clé mènerait toujours au même secret.
        let weak = hello(&[(tlv::STEP, &[2]), (tlv::PUBLIC_KEY, &[0; 32]), (tlv::ENCRYPTED, &[0; 32])]);
        assert!(matches!(verify.heard(&weak, &known), Err(Refusal::Stranger)));
        let (verify, _) = Verify::start().unwrap();
        let busy = hello(&[(tlv::STEP, &[2]), (tlv::ERROR, &[7])]);
        assert!(matches!(verify.heard(&busy, &known), Err(Refusal::Refused(7))));
        let (setup, _) = Setup::start();
        assert!(matches!(setup.heard(&Value::Null), Err(Refusal::Nonsense)));
        assert!(matches!(Setup::start().0.heard(&hello(&[(tlv::STEP, &[4])])), Err(Refusal::Nonsense)));
    }
}
