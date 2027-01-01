//! Les textes d'une extension dans d'autres langues, écrits dans sa fiche.
//!
//! Une extension parle dans la langue de son auteur. Sans ces traductions, chaque
//! nouvelle extension demanderait une nouvelle version de Genkano.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cards::clean;

const MAX_LANGUAGES: usize = 10;
const MAX_PHRASES: usize = 500;
const MAX_PHRASE: usize = 1000;
const MAX_HOLES: usize = 3;
/// Une phrase presque vide se reconnaîtrait dans n'importe quel texte.
const MIN_LETTERS: usize = 3;

/// Des traductions qui pourraient tromper ou bloquer l'interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "des traductions vont dans {MAX_LANGUAGES} langues au plus, comme « en », avec {MAX_PHRASES} phrases de {MAX_PHRASE} caractères au plus et {MAX_HOLES} trous, les mêmes des deux côtés"
)]
pub struct InvalidTranslations;

/// Les phrases d'une langue : celle de l'extension, puis sa traduction.
pub type Phrases = BTreeMap<String, String>;

/// Les textes d'une extension, par langue.
///
/// Une partie qui change est un trou, comme `{code}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<String, Phrases>")]
pub struct Translations(BTreeMap<String, Phrases>);

impl TryFrom<BTreeMap<String, Phrases>> for Translations {
    type Error = InvalidTranslations;

    fn try_from(written: BTreeMap<String, Phrases>) -> Result<Self, InvalidTranslations> {
        let named = |language: &String| language.len() == 2 && language.bytes().all(|b| b.is_ascii_lowercase());
        let right = written.len() <= MAX_LANGUAGES
            && written.keys().all(named)
            && written.values().all(|phrases| {
                phrases.len() <= MAX_PHRASES && phrases.iter().all(|(from, to)| is_translated(from, to))
            });
        if right { Ok(Self(written)) } else { Err(InvalidTranslations) }
    }
}

impl Translations {
    /// Aucune langue.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Les phrases de cette langue.
    pub fn phrases(&self, language: &str) -> Option<&Phrases> {
        self.0.get(language)
    }

    /// Réunit les phrases de plusieurs extensions. Deux extensions qui traduisent
    /// autrement la même phrase la perdent toutes les deux : aucune ne change ce que dit
    /// l'autre.
    pub fn union<'a>(all: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut union: BTreeMap<String, BTreeMap<&str, Option<&str>>> = BTreeMap::new();
        for (language, phrases) in all.into_iter().flat_map(|one| &one.0) {
            let known = union.entry(language.clone()).or_default();
            for (from, to) in phrases {
                let agreed = known.entry(from).or_insert(Some(to));
                if *agreed != Some(to) {
                    *agreed = None;
                }
            }
        }
        let kept = |phrases: BTreeMap<&str, Option<&str>>| {
            phrases.into_iter().filter_map(|(from, to)| Some((from.to_owned(), to?.to_owned()))).collect()
        };
        Self(union.into_iter().map(|(language, phrases)| (language, kept(phrases))).collect())
    }
}

fn is_translated(from: &str, to: &str) -> bool {
    let plain = |text: &str| !text.is_empty() && text.chars().count() <= MAX_PHRASE && clean(text) == text;
    plain(from)
        && plain(to)
        && holes(from).is_some_and(|(names, letters)| {
            letters >= MIN_LETTERS
                && names.len() <= MAX_HOLES
                && holes(to).is_some_and(|(used, _)| used.iter().all(|name| names.contains(name)))
        })
}

/// Le nom de chaque trou, et le nombre de lettres autour. Rend `None` si un trou est mal
/// écrit, ou s'il revient : l'interface ne saurait pas quelle partie garder.
fn holes(text: &str) -> Option<(BTreeSet<&str>, usize)> {
    let mut names = BTreeSet::new();
    let mut parts = text.split('{');
    let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).count();
    let first = parts.next()?;
    if first.contains('}') {
        return None;
    }
    let mut count = letters(first);
    for part in parts {
        let (name, rest) = part.split_once('}')?;
        let named = !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase());
        if !named || rest.contains('}') || !names.insert(name) {
            return None;
        }
        count += letters(rest);
    }
    Some((names, count))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(language: &str, from: &str, to: &str) -> Result<Translations, serde_json::Error> {
        serde_json::from_value(json!({ language: { from: to } }))
    }

    #[test]
    fn a_translation_is_checked() {
        assert!(read("en", "le robot a refusé ({code})", "the robot refused ({code})").is_ok());
        assert!(read("en", "le robot a refusé ({code})", "the robot refused").is_ok());
        let long = "a".repeat(MAX_PHRASE + 1);
        for (language, from, to) in [
            ("english", "Douce", "Quiet"),
            ("EN", "Douce", "Quiet"),
            ("en", "", "Quiet"),
            ("en", "Douce", ""),
            ("en", "Douce", "Qui\net"),
            ("en", "Douce", "Qui\u{202e}et"),
            ("en", "Douce", &long),
            ("en", "{all}", "{all}"),
            ("en", "{one} {other}", "{other}"),
            ("en", "le {a} et {a}", "the {a}"),
            ("en", "le robot {A}", "the robot {A}"),
            ("en", "le robot {code", "the robot"),
            ("en", "le robot code}", "the robot"),
            ("en", "le robot {code}", "the robot {other}"),
            ("en", "trop de trous {a} {b} {c} {d}", "too many"),
        ] {
            assert!(read(language, from, to).is_err(), "{language} {from} {to}");
        }
    }

    #[test]
    fn an_extension_does_not_change_what_another_says() {
        let one = json!({"en": {"Douce": "Quiet", "Forte": "Strong"}});
        let other = json!({"en": {"Douce": "Quiet", "Forte": "Broken"}, "es": {"Forte": "Fuerte"}});
        let all: Vec<Translations> = [one, other].into_iter().map(|one| serde_json::from_value(one).unwrap()).collect();
        let union = Translations::union(&all);
        let expected = json!({"en": {"Douce": "Quiet"}, "es": {"Forte": "Fuerte"}});
        assert_eq!(serde_json::to_value(union).unwrap(), expected);
    }
}
