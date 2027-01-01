//! Le catalogue du magasin : les extensions publiées, prêtes à installer.
//!
//! Il est écrit par `publish-extensions` et lu par le serveur. Une maison plus
//! ancienne le lit aussi : ce qu'elle ne comprend pas est laissé de côté.

use std::collections::BTreeSet;

use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};

use crate::{MAX_PROGRAM, Manifest};

/// L'interface que cet hôte offre aux extensions, celle de `wit/extension.wit`.
/// Tant qu'elle commence par 0, chaque deuxième nombre est incompatible.
pub const INTERFACE: &str = "0.12";

/// Une version publiée : trois nombres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// Lit « 1.2.3 », suivi ou non du commit d'une version de développement.
    pub fn read(text: &str) -> Option<Self> {
        let mut parts = text.split('+').next()?.split('.').map(|part| part.parse().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// Ce que le magasin a vérifié d'une version. Voir le dépôt `Genkano/store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Badge {
    /// Maintenue par l'organisation Genkano.
    Official,
    /// Relue par deux personnes.
    Verified,
    /// Passée par les contrôles automatiques seulement.
    Checked,
    /// Une vérification que cette version de Genkano ne connaît pas.
    #[serde(other)]
    Unknown,
}

/// Une extension du magasin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawOffer")]
pub struct Offer {
    /// L'interface pour laquelle elle est compilée.
    interface: String,
    /// L'empreinte SHA-256 du programme, en hexadécimal.
    sha256: String,
    /// La taille du programme, en octets.
    size: usize,
    /// La même fiche que dans le programme : on lit ce qu'elle demande avant de l'installer.
    manifest: Manifest,
    /// Écrit par le magasin après ses contrôles. Un autre magasin n'en a pas.
    #[serde(skip_serializing_if = "Option::is_none")]
    badge: Option<Badge>,
}

#[derive(Deserialize)]
struct RawOffer {
    interface: String,
    sha256: String,
    size: usize,
    manifest: Manifest,
    #[serde(default)]
    badge: Option<Badge>,
}

/// Une offre que le magasin n'aurait pas dû publier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cette offre du magasin n'est pas valable")]
pub struct InvalidOffer;

impl TryFrom<RawOffer> for Offer {
    type Error = InvalidOffer;

    fn try_from(RawOffer { interface, sha256, size, manifest, badge }: RawOffer) -> Result<Self, InvalidOffer> {
        // Le numéro sert à comparer et à nommer le fichier : une seule écriture possible.
        let plain = Version::read(manifest.version()).is_some_and(|version| version.to_string() == manifest.version());
        if !plain || size > MAX_PROGRAM {
            return Err(InvalidOffer);
        }
        Ok(Self { interface, sha256, size, manifest, badge })
    }
}

impl Offer {
    /// L'offre de ce programme, compilé pour l'interface de cet hôte.
    pub fn of(program: &[u8]) -> Result<Self, String> {
        let manifest = Manifest::within(program)?;
        let (interface, sha256) = (INTERFACE.into(), fingerprint(program));
        let raw = RawOffer { interface, sha256, size: program.len(), manifest, badge: None };
        raw.try_into().map_err(|_| "sa version doit s'écrire en trois nombres, comme 1.2.3".into())
    }

    /// Sa fiche.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Ce que le magasin a vérifié.
    pub fn badge(&self) -> Option<Badge> {
        self.badge
    }

    /// La taille du programme, en octets.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Le nom du fichier publié.
    pub fn file(&self) -> String {
        format!("{}-{}.wasm", self.manifest.id().as_str(), self.manifest.version())
    }

    /// Ce programme est bien celui qui est annoncé.
    pub fn matches(&self, program: &[u8]) -> bool {
        self.sha256 == fingerprint(program) && Manifest::within(program).is_ok_and(|manifest| manifest == self.manifest)
    }

    /// Elle est plus récente que cette version. Une version écrite autrement
    /// vient d'un fichier : rien ne dit laquelle est la plus récente.
    pub fn newer_than(&self, version: &str) -> bool {
        self.version() > Version::read(version) && Version::read(version).is_some()
    }

    fn version(&self) -> Option<Version> {
        Version::read(self.manifest.version())
    }
}

/// L'empreinte SHA-256 d'un programme, en hexadécimal.
pub(crate) fn fingerprint(program: &[u8]) -> String {
    digest(&SHA256, program).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Chaque extension y est une fois par interface, dans sa dernière version : une
/// maison pas encore à jour garde les siennes.
#[derive(Deserialize)]
struct Catalog {
    extensions: Vec<serde_json::Value>,
    /// Les empreintes des programmes retirés du magasin, trop dangereux pour rester en marche.
    #[serde(default)]
    withdrawn: BTreeSet<String>,
}

/// Ce que le magasin propose à cet hôte, et ce qu'il a retiré.
#[derive(Debug, Clone, Default)]
pub struct Shelves {
    /// Une offre par extension.
    pub offers: Vec<Offer>,
    /// Les empreintes des programmes retirés, comme [`Program::fingerprint`](crate::Program::fingerprint).
    pub withdrawn: BTreeSet<String>,
}

/// Lit le catalogue, avec les offres faites pour cet hôte. Celles d'une autre interface, ou
/// illisibles, sont ignorées : le magasin sert plusieurs versions de Genkano.
pub fn shelves(written: &[u8]) -> Option<Shelves> {
    let Catalog { extensions, withdrawn } = serde_json::from_slice(written).ok()?;
    let mut known: Vec<Offer> = Vec::new();
    for offer in extensions.into_iter().filter(|offer| offer["interface"] == INTERFACE) {
        let offer: Offer = match serde_json::from_value(offer) {
            Ok(offer) => offer,
            Err(error) => {
                tracing::warn!(%error, "offre du magasin ignorée");
                continue;
            }
        };
        match known.iter_mut().find(|known| known.manifest.id() == offer.manifest.id()) {
            Some(known) if known.version() < offer.version() => *known = offer,
            Some(_) => {}
            None => known.push(offer),
        }
    }
    Some(Shelves { offers: known, withdrawn })
}

/// Le catalogue avec ces offres en plus, et celles qui sont nouvelles. Les
/// offres des autres interfaces sont gardées telles quelles.
pub fn publish(published: &[u8], added: Vec<Offer>) -> Result<(Vec<u8>, Vec<Offer>), serde_json::Error> {
    let Catalog { mut extensions, withdrawn } = serde_json::from_slice(published)?;
    let mut fresh = Vec::new();
    for offer in added {
        let same = |known: &serde_json::Value| {
            known["interface"] == offer.interface.as_str() && known["manifest"]["id"] == offer.manifest.id().as_str()
        };
        let old = extensions.iter().filter(|known| same(known));
        let newest = old.filter_map(|known| Version::read(known["manifest"]["version"].as_str()?)).max();
        if newest >= offer.version() {
            continue;
        }
        extensions.retain(|known| !same(known));
        extensions.push(serde_json::to_value(&offer)?);
        fresh.push(offer);
    }
    let written = serde_json::to_vec_pretty(&serde_json::json!({ "extensions": extensions, "withdrawn": withdrawn }))?;
    Ok((written, fresh))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn offer(id: &str, version: &str) -> serde_json::Value {
        let manifest = json!({"id": id, "name": "Essai", "version": version});
        json!({"interface": INTERFACE, "sha256": "00", "size": 10, "manifest": manifest})
    }

    fn written(offers: &[serde_json::Value]) -> Vec<u8> {
        json!({ "extensions": offers }).to_string().into_bytes()
    }

    fn versions(written: &[u8]) -> Vec<String> {
        shelves(written).unwrap().offers.iter().map(Offer::file).collect()
    }

    #[test]
    fn the_interface_is_the_one_described() {
        let described = include_str!("../wit/extension.wit");
        assert!(described.contains(&format!("package genkano:extension@{INTERFACE}.")));
    }

    #[test]
    fn only_what_this_host_understands_is_offered() {
        let mut later = offer("later", "1.0.0");
        later["interface"] = json!("9.0");
        let mut curious = offer("curious", "1.0.0");
        curious["manifest"]["permissions"] = json!({"mind": true});
        let mut huge = offer("huge", "1.0.0");
        huge["size"] = json!(MAX_PROGRAM + 1);
        let known = [offer("a", "0.10.0"), offer("a", "0.9.0"), offer("a", "0.11"), offer("b", "01.0.0")];
        let all = [&known[..], &[later, curious, huge, json!(3)]].concat();
        assert_eq!(versions(&written(&all)), ["a-0.10.0.wasm"]);
        assert!(shelves(b"[]").is_none());
        assert!(shelves(b"<html>").is_none());
    }

    #[test]
    fn a_badge_and_a_withdrawal_are_read_and_kept() {
        let badged = |badge: &str| {
            let mut offer = offer(badge, "1.0.0");
            offer["badge"] = json!(badge);
            offer
        };
        let all = [offer("a", "1.0.0"), badged("official"), badged("checked"), badged("later")];
        let written = json!({ "extensions": all, "withdrawn": ["00ff"] }).to_string().into_bytes();
        let (written, _) = publish(&written, Vec::new()).unwrap();
        let read = shelves(&written).unwrap();
        let badges: Vec<_> = read.offers.iter().map(Offer::badge).collect();
        assert_eq!(badges, [None, Some(Badge::Official), Some(Badge::Checked), Some(Badge::Unknown)]);
        assert!(read.withdrawn.contains("00ff"));
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        let offer: Offer = serde_json::from_value(offer("a", "0.10.0")).unwrap();
        for (installed, newer) in [("0.9.0", true), ("0.10.0", false), ("1.0.0", false), ("beta", false)] {
            assert_eq!(offer.newer_than(installed), newer, "{installed}");
        }
    }

    #[test]
    fn publishing_keeps_older_homes_served() {
        let read = |value| serde_json::from_value::<Offer>(value).unwrap();
        let mut older = offer("a", "0.1.0");
        older["interface"] = json!("0.7");
        older["later"] = json!("inconnu");
        let start = written(&[older.clone(), offer("a", "0.2.0"), offer("b", "0.2.0")]);
        let new = vec![read(offer("a", "0.3.0")), read(offer("b", "0.2.0")), read(offer("c", "0.1.0"))];
        let (result, fresh) = publish(&start, new).unwrap();
        assert_eq!(fresh.iter().map(Offer::file).collect::<Vec<_>>(), ["a-0.3.0.wasm", "c-0.1.0.wasm"]);
        let all: serde_json::Value = serde_json::from_slice(&result).unwrap();
        assert!(all["extensions"].as_array().unwrap().contains(&older));
        assert_eq!(versions(&result), ["b-0.2.0.wasm", "a-0.3.0.wasm", "c-0.1.0.wasm"]);
    }
}
