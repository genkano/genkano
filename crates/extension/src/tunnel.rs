//! L'accès à la maison depuis Internet : ce que l'hôte demande à l'extension qui
//! prépare le tunnel, et ce qu'il accepte en retour.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use getrandom::SysRng;
use getrandom::rand_core::TryRng;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::oneshot;

use crate::runtime::bindings::genkano::extension::{tunnel, types};

/// Quelques demandes à Cloudflare, de dix secondes au plus chacune.
pub(crate) const EXPOSE_TIME: Duration = Duration::from_secs(60);
const MAX_HOSTNAME: usize = 253;
const MAX_LABEL: usize = 63;

/// Un nom qu'Internet ne peut pas trouver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("Écris un nom de domaine complet, comme maison.example.com.")]
pub struct InvalidHostname;

/// Le nom de la maison sur Internet, en minuscules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hostname(String);

impl Hostname {
    /// Le texte du nom.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Hostname {
    type Error = InvalidHostname;

    /// Accepte aussi l'adresse copiée d'un navigateur.
    fn try_from(text: String) -> Result<Self, InvalidHostname> {
        let text = text.trim().to_ascii_lowercase();
        let text = text.strip_prefix("https://").unwrap_or(&text).trim_end_matches(['/', '.']);
        let label = |label: &str| {
            let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            (1..=MAX_LABEL).contains(&label.len())
                && label.chars().all(known)
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        // Le dernier morceau d'une adresse IP est un nombre.
        let numeric = text.rsplit('.').next().is_some_and(|end| end.chars().all(|c| c.is_ascii_digit()));
        if text.len() > MAX_HOSTNAME || !text.contains('.') || numeric || !text.split('.').all(label) {
            return Err(InvalidHostname);
        }
        Ok(Self(text.to_owned()))
    }
}

impl From<Hostname> for String {
    fn from(hostname: Hostname) -> Self {
        hostname.0
    }
}

/// Ce qui prouve à Cloudflare que ce programme tient le tunnel, en base64. Il ne
/// s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq)]
pub struct TunnelSecret(String);

impl TunnelSecret {
    /// Un nouveau secret, ou `None` si le système ne donne pas de hasard.
    pub fn random() -> Option<Self> {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        // 33 octets s'écrivent en 44 lettres, sans remplissage.
        let mut bytes = [0; 33];
        SysRng.try_fill_bytes(&mut bytes).ok()?;
        let text = bytes.chunks(3).flat_map(|three| {
            let bits = three.iter().fold(0, |bits, byte| bits << 8 | usize::from(*byte));
            [18, 12, 6, 0].map(|shift| char::from(ALPHABET[bits >> shift & 63]))
        });
        Some(Self(text.collect()))
    }

    /// Un secret déjà enregistré.
    pub fn known(text: String) -> Self {
        Self(text)
    }

    /// Le secret. Il ne va qu'à Cloudflare et sur le disque de la maison.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for TunnelSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TunnelSecret(…)")
    }
}

/// Une demande de tunnel.
pub struct Exposure {
    /// Le nom choisi.
    pub hostname: Hostname,
    /// Le jeton de la personne, oublié ensuite.
    pub token: String,
    /// Le secret du tunnel à créer.
    pub secret: TunnelSecret,
}

/// Un tunnel prêt chez Cloudflare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Le compte Cloudflare.
    pub account: String,
    /// L'identifiant du tunnel.
    pub tunnel: String,
}

impl TryFrom<tunnel::Route> for Route {
    type Error = ExposureError;

    /// Ces textes vont dans les réglages d'un programme : rien d'autre n'y entre.
    fn try_from(tunnel::Route { account, tunnel }: tunnel::Route) -> Result<Self, ExposureError> {
        let hexadecimal = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
        let parts: Vec<_> = tunnel.split('-').collect();
        let uuid =
            parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|part| hexadecimal(part));
        if account.len() != 32 || !hexadecimal(&account) || !uuid {
            return Err(ExposureError::Refused);
        }
        Ok(Self { account, tunnel })
    }
}

/// Le tunnel n'est pas prêt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExposureError {
    /// Le jeton est faux ou trop limité.
    #[error(
        "Cloudflare refuse ce jeton. Vérifie qu'il est complet et qu'il a les trois droits demandés sur ce domaine."
    )]
    Denied,
    /// Le domaine est ailleurs.
    #[error("Ce domaine n'est pas dans le compte Cloudflare de ce jeton, ou le jeton n'a pas le droit de le lire.")]
    UnknownDomain,
    /// Le nom n'aurait pas de certificat.
    #[error(
        "Choisis un nom juste sous ton domaine, comme maison.example.com. Cloudflare ne chiffre pas les noms plus longs."
    )]
    TooDeep,
    /// Le nom sert déjà.
    #[error("Ce nom mène déjà ailleurs. Choisis-en un autre, ou retire-le d'abord des réglages DNS de Cloudflare.")]
    NameTaken,
    /// Cloudflare est muet.
    #[error("Cloudflare ne répond pas. Vérifie la connexion à Internet, puis réessaie.")]
    Unreachable,
    /// Une réponse inattendue.
    #[error("Cloudflare a refusé de créer le tunnel. Le journal de Genkano dit pourquoi.")]
    Refused,
    /// L'extension est tombée ou arrêtée.
    #[error("L'extension Cloudflare Tunnel est arrêtée. Remets-la en marche dans « Extensions ».")]
    Stopped,
}

impl From<tunnel::Failure> for ExposureError {
    fn from(failure: tunnel::Failure) -> Self {
        match failure {
            tunnel::Failure::Denied => Self::Denied,
            tunnel::Failure::UnknownDomain => Self::UnknownDomain,
            tunnel::Failure::TooDeep => Self::TooDeep,
            tunnel::Failure::NameTaken => Self::NameTaken,
            tunnel::Failure::Unreachable => Self::Unreachable,
            tunnel::Failure::Refused => Self::Refused,
        }
    }
}

type Reply = oneshot::Sender<Result<Route, ExposureError>>;

pub(crate) struct Exposing {
    pub(crate) exposure: Exposure,
    pub(crate) reply: Reply,
}

/// Les demandes que l'extension n'a pas encore servies.
#[derive(Default)]
pub(crate) struct Exposings {
    next: u64,
    waiting: BTreeMap<u64, Reply>,
}

impl Exposings {
    pub(crate) fn open(&mut self, Exposing { exposure, reply }: Exposing) -> types::Exposure {
        self.waiting.retain(|_, reply| !reply.is_closed());
        self.next += 1;
        self.waiting.insert(self.next, reply);
        let Exposure { hostname, token, secret } = exposure;
        types::Exposure { id: self.next, hostname: hostname.into(), token, secret: secret.0 }
    }

    pub(crate) fn answer(&mut self, exposure: u64, answer: Result<Route, ExposureError>) {
        if let Some(reply) = self.waiting.remove(&exposure) {
            // La personne a pu partir entre-temps.
            let _ = reply.send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hostname_is_complete() {
        let read = |text: &str| Hostname::try_from(text.to_owned()).map(String::from);
        for text in ["maison.example.com", " Maison.Example.com. ", "https://maison.example.com/"] {
            assert_eq!(read(text).as_deref(), Ok("maison.example.com"), "{text}");
        }
        for text in
            ["", "maison", "192.168.1.4", "maison.example.com/a", "a b.com", "-a.com", "*.example.com", "é.fr", "a..b"]
        {
            assert_eq!(read(text), Err(InvalidHostname), "{text}");
        }
    }

    #[test]
    fn a_secret_is_long_and_hidden() {
        let [one, other] = [(); 2].map(|()| TunnelSecret::random().unwrap());
        assert_eq!(one.as_str().len(), 44);
        assert_ne!(one, other);
        assert_eq!(format!("{one:?}"), "TunnelSecret(…)");
    }

    #[test]
    fn only_a_real_route_is_kept() {
        let route =
            |account: &str, id: &str| Route::try_from(tunnel::Route { account: account.into(), tunnel: id.into() });
        let (account, id) = ("0123456789abcdef0123456789abcdef", "6ff42ae2-765d-4adf-8112-31c55c1551ef");
        assert!(route(account, id).is_ok());
        for (account, id) in [("../etc", id), (account, "6ff42ae2"), (account, "6ff42ae2-765d-4adf-8112-31c55c1551e\n")]
        {
            assert_eq!(route(account, id), Err(ExposureError::Refused));
        }
    }
}
