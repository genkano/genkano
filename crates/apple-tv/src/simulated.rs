//! Une Apple TV simulée, pour les essais.
#![allow(clippy::unwrap_used)]

use ed25519_dalek::{Signer, SigningKey};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::crypto::{self, Key};
use crate::frame::{Keys, Kind, Wire};
use crate::opack::{Value, map};
use crate::pairing::{AUTHENTICATION, FIELDS, identifier, setup_key, signed};
use crate::srp::device::Device;
use crate::tlv::{self, Fields};

/// Une Apple TV simulée, écrite avec les mêmes calculs que Genkano. Ceux du code
/// sont vérifiés dans `srp.rs` contre une autre bibliothèque.
pub struct Apple {
    code: String,
    wire: Wire,
    own: SigningKey,
    id: String,
    known: Option<(Vec<u8>, Key)>,
    setup: Option<Device>,
    verify: Option<(Key, Key, Keys, Vec<u8>)>,
    /// Elle accepte une connexion.
    pub reachable: bool,
    /// Elle ne répond plus.
    pub mute: bool,
    /// Elle n'est pas en veille.
    pub awake: bool,
    /// Elle dit si elle est en veille.
    pub speaks: bool,
    /// Le volume, de 0 à 1, si elle le règle.
    pub volume: Option<f64>,
    /// Les touches, et si elles sont appuyées (1) ou relâchées (2).
    pub pressed: Vec<(u64, u64)>,
}

impl Apple {
    /// Affichera ce code.
    pub fn new(code: &str) -> Self {
        Self {
            code: code.into(),
            wire: Wire::default(),
            own: SigningKey::from_bytes(&crypto::random().unwrap()),
            id: identifier().unwrap(),
            known: None,
            setup: None,
            verify: None,
            reachable: true,
            mute: false,
            awake: true,
            speaks: true,
            volume: None,
            pressed: Vec::new(),
        }
    }

    /// Une connexion s'ouvre.
    pub fn opened(&mut self) {
        self.wire = Wire::default();
    }

    /// Oublie Genkano.
    pub fn forget(&mut self) {
        self.known = None;
    }

    pub(crate) fn tell(&mut self, value: &Value) -> Vec<u8> {
        self.wire.write(Kind::MESSAGE, value)
    }

    /// Répond à ce que Genkano envoie.
    pub fn heard(&mut self, data: &[u8]) -> Vec<u8> {
        self.wire.push(data);
        let mut out = Vec::new();
        while let Some((kind, value)) = self.wire.next().unwrap() {
            if self.mute {
                continue;
            }
            out.extend(match kind {
                Kind::SETUP_START | Kind::SETUP_NEXT => {
                    let reply = self.setup(&value);
                    self.wire.write(Kind::SETUP_NEXT, &map([(FIELDS, reply.into())]))
                }
                Kind::VERIFY_START | Kind::VERIFY_NEXT => {
                    let (reply, keys) = self.verify(&value);
                    let reply = self.wire.write(Kind::VERIFY_NEXT, &map([(FIELDS, reply.into())]));
                    if let Some(keys) = keys {
                        self.wire.encrypt(keys);
                    }
                    reply
                }
                _ => self.message(&value).map(|reply| self.tell(&reply)).unwrap_or_default(),
            });
        }
        out
    }

    fn setup(&mut self, value: &Value) -> Vec<u8> {
        let fields = Fields::read(value.get(FIELDS).unwrap().bytes().unwrap()).unwrap();
        match fields.get(tlv::STEP).unwrap() {
            [1] => {
                let device = Device::new(&self.code);
                let reply =
                    tlv::written(&[(tlv::STEP, &[2]), (tlv::SALT, &device.salt), (tlv::PUBLIC_KEY, &device.public)]);
                self.setup = Some(device);
                reply
            }
            [3] => {
                let device = self.setup.as_mut().unwrap();
                let (theirs, proof) = (fields.get(tlv::PUBLIC_KEY).unwrap(), fields.get(tlv::PROOF).unwrap());
                match device.checked(theirs, proof) {
                    Some(proof) => tlv::written(&[(tlv::STEP, &[4]), (tlv::PROOF, &proof)]),
                    None => tlv::written(&[(tlv::STEP, &[4]), (tlv::ERROR, &[AUTHENTICATION])]),
                }
            }
            _ => {
                let shared = self.setup.take().unwrap().shared.unwrap();
                let key = setup_key(&shared).unwrap();
                let sealed = fields.get(tlv::ENCRYPTED).unwrap();
                let card = crypto::opened(&key, crypto::step(b"PS-Msg05"), sealed, &[]).unwrap();
                let card = Fields::read(&card).unwrap();
                let (id, public) = (card.get(tlv::IDENTIFIER).unwrap(), card.get(tlv::PUBLIC_KEY).unwrap());
                let public: Key = public.try_into().unwrap();
                let bound = |who: &str| {
                    let text = |end| format!("Pair-Setup-{who}-Sign-{end}");
                    crypto::derived(&text("Salt"), &text("Info"), &shared).unwrap()
                };
                let message = [&bound("Controller")[..], id, &public].concat();
                signed(&public, &message, card.get(tlv::SIGNATURE).unwrap()).unwrap();
                self.known = Some((id.to_vec(), public));
                let own = self.own.verifying_key().to_bytes();
                let message = [&bound("Accessory")[..], self.id.as_bytes(), &own].concat();
                let info = map([("name", "Salon".into()), ("model", "AppleTV14,1".into())]).written();
                let card = tlv::written(&[
                    (tlv::IDENTIFIER, self.id.as_bytes()),
                    (tlv::PUBLIC_KEY, &own),
                    (tlv::SIGNATURE, &self.own.sign(&message).to_bytes()),
                    (tlv::INFO, &info),
                ]);
                let sealed = crypto::sealed(&key, crypto::step(b"PS-Msg06"), &card, &[]).unwrap();
                tlv::written(&[(tlv::STEP, &[6]), (tlv::ENCRYPTED, &sealed)])
            }
        }
    }

    fn verify(&mut self, value: &Value) -> (Vec<u8>, Option<Keys>) {
        let fields = Fields::read(value.get(FIELDS).unwrap().bytes().unwrap()).unwrap();
        if fields.get(tlv::STEP) == Some(&[1]) {
            let theirs: Key = fields.get(tlv::PUBLIC_KEY).unwrap().try_into().unwrap();
            let secret = StaticSecret::from(crypto::random::<32>().unwrap());
            let ours = PublicKey::from(&secret).to_bytes();
            let shared = secret.diffie_hellman(&PublicKey::from(theirs)).to_bytes();
            let derived = |salt, info| crypto::derived(salt, info, &shared).unwrap();
            let passing = derived("Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
            let message = [&ours[..], self.id.as_bytes(), &theirs].concat();
            let signature = self.own.sign(&message).to_bytes();
            let card = tlv::written(&[(tlv::IDENTIFIER, self.id.as_bytes()), (tlv::SIGNATURE, &signature)]);
            let sealed = crypto::sealed(&passing, crypto::step(b"PV-Msg02"), &card, &[]).unwrap();
            let keys = Keys { ours: derived("", "ClientEncrypt-main"), theirs: derived("", "ServerEncrypt-main") };
            self.verify = Some((passing, ours, keys.mirrored(), theirs.to_vec()));
            let fields = [(tlv::STEP, &[2][..]), (tlv::PUBLIC_KEY, &ours), (tlv::ENCRYPTED, &sealed)];
            return (tlv::written(&fields), None);
        }
        let (passing, ours, keys, theirs) = self.verify.take().unwrap();
        let sealed = fields.get(tlv::ENCRYPTED).unwrap();
        let card = crypto::opened(&passing, crypto::step(b"PV-Msg03"), sealed, &[]).unwrap();
        let card = Fields::read(&card).unwrap();
        let id = card.get(tlv::IDENTIFIER).unwrap();
        let message = [&theirs[..], id, &ours].concat();
        let signature = card.get(tlv::SIGNATURE).unwrap();
        let known = self.known.as_ref().filter(|(known, _)| known == id);
        if known.is_some_and(|(_, public)| signed(public, &message, signature).is_ok()) {
            (tlv::written(&[(tlv::STEP, &[4])]), Some(keys))
        } else {
            (tlv::written(&[(tlv::STEP, &[4]), (tlv::ERROR, &[AUTHENTICATION])]), None)
        }
    }

    fn message(&mut self, value: &Value) -> Option<Value> {
        let content = value.get("_c").unwrap();
        let asked = |name| content.get(name).and_then(Value::int);
        let reply = match value.get("_i").unwrap().text().unwrap() {
            "_interest" => {
                let wanted = content.get("_regEvents") == Some(&Value::List(vec!["_iMC".into()]));
                let content = map([("_mcF", 0.into())]);
                return wanted.then(|| map([("_i", "_iMC".into()), ("_t", 1.into()), ("_c", content)]));
            }
            "_systemInfo" | "_touchStart" | "_sessionStart" | "TVRCSessionStart" => Some(map([])),
            "FetchAttentionState" if self.speaks => Some(map([("state", if self.awake { 3 } else { 1 }.into())])),
            "_hidC" => {
                let (key, side) = (asked("_hidC").unwrap(), asked("_hBtS").unwrap());
                match key {
                    12 | 13 => self.awake = key == 13,
                    _ => self.pressed.push((key, side)),
                }
                Some(map([]))
            }
            "_mcc" => match (asked("_mcc").unwrap(), self.volume) {
                (5, Some(volume)) => Some(map([("_vol", volume.into())])),
                (6, Some(_)) => {
                    self.volume = content.get("_vol").unwrap().number();
                    Some(map([]))
                }
                (1 | 2, Some(_)) => Some(map([])),
                _ => None,
            },
            _ => None,
        };
        let (name, number) = (value.get("_i").unwrap().clone(), value.get("_x").unwrap().clone());
        let (end, content) = match reply {
            Some(content) => ("_c", content),
            None => ("_em", "No request handler".into()),
        };
        Some(map([("_i", name), ("_t", 3.into()), ("_x", number), (end, content)]))
    }
}

impl Apple {
    /// Annonce qu'elle joue, avec ce volume si elle le règle.
    pub fn plays(&mut self, playing: bool, volume: Option<f64>) -> Vec<u8> {
        self.volume = volume;
        let controls = if playing { 2 } else { 1 } | if volume.is_some() { 0x100 } else { 0 };
        self.tell(&map([("_i", "_iMC".into()), ("_t", 1.into()), ("_c", map([("_mcF", controls.into())]))]))
    }
}
