use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::InvalidManifest;
use crate::manifest::well_named;
use crate::runtime::bindings::rusty_home::extension::cards;

const MAX_CARDS: usize = 6;
const MAX_LINES: usize = 8;
const MAX_BUTTONS: usize = 3;
const MAX_TITLE: usize = 60;
const MAX_LABEL: usize = 40;
const MAX_VALUE: usize = 100;

/// Identifie une carte ou un bouton dans une extension.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CardId(String);

impl CardId {
    /// Le texte de l'identifiant.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CardId {
    type Error = InvalidManifest;

    fn try_from(id: String) -> Result<Self, InvalidManifest> {
        well_named(id).map(Self)
    }
}

impl From<CardId> for String {
    fn from(id: CardId) -> Self {
        id.0
    }
}

/// Une carte vérifiée. L'interface la dessine, l'extension n'en donne que les textes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    id: CardId,
    title: String,
    lines: Vec<Line>,
    buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Line {
    label: String,
    value: String,
    important: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Button {
    id: CardId,
    label: String,
}

impl Card {
    /// L'identifiant de la carte, unique dans l'extension.
    pub fn id(&self) -> &CardId {
        &self.id
    }

    /// La carte a ce bouton.
    pub fn has_button(&self, id: &CardId) -> bool {
        self.buttons.iter().any(|button| button.id == *id)
    }
}

/// Vérifie les cartes d'une extension.
pub(crate) fn checked(cards: Vec<cards::Card>) -> Result<Vec<Card>, cards::Refusal> {
    use cards::Refusal;
    if cards.len() > MAX_CARDS {
        return Err(Refusal::TooMany);
    }
    let mut known = BTreeSet::new();
    let shown = cards.into_iter().map(|cards::Card { id, title, lines, buttons }| {
        if lines.len() > MAX_LINES || buttons.len() > MAX_BUTTONS {
            return Err(Refusal::TooMany);
        }
        let mut pressed = BTreeSet::new();
        Ok(Card {
            id: unique(&mut known, id)?,
            title: named(&title, MAX_TITLE)?,
            lines: lines
                .into_iter()
                .map(|cards::Line { label, value, important }| {
                    Ok(Line { label: named(&label, MAX_LABEL)?, value: text(&value, MAX_VALUE)?, important })
                })
                .collect::<Result<_, _>>()?,
            buttons: buttons
                .into_iter()
                .map(|cards::Button { id, label }| {
                    Ok(Button { id: unique(&mut pressed, id)?, label: named(&label, MAX_LABEL)? })
                })
                .collect::<Result<_, _>>()?,
        })
    });
    shown.collect()
}

fn unique(known: &mut BTreeSet<CardId>, id: String) -> Result<CardId, cards::Refusal> {
    let id = CardId::try_from(id).map_err(|_| cards::Refusal::InvalidId)?;
    if known.insert(id.clone()) { Ok(id) } else { Err(cards::Refusal::InvalidId) }
}

fn named(written: &str, most: usize) -> Result<String, cards::Refusal> {
    let text = text(written, most)?;
    if text.is_empty() { Err(cards::Refusal::Empty) } else { Ok(text) }
}

fn text(written: &str, most: usize) -> Result<String, cards::Refusal> {
    let text = clean(written);
    if text.chars().count() > most { Err(cards::Refusal::TooLong) } else { Ok(text) }
}

/// Un texte sur une ligne, sans caractère qui changerait l'ordre des voisins.
pub(crate) fn clean(written: &str) -> String {
    let reorders = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let text: String =
        written.chars().filter(|c| !reorders(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use cards::Refusal;

    use super::*;

    fn card(id: &str) -> cards::Card {
        let line = cards::Line { label: "Maximum".into(), value: "33 °C".into(), important: false };
        let button = cards::Button { id: "close".into(), label: "Fermer".into() };
        cards::Card { id: id.into(), title: "Volets".into(), lines: vec![line], buttons: vec![button] }
    }

    #[test]
    fn cards_have_bounds() {
        let refused = |change: fn(&mut cards::Card)| {
            let mut changed = card("a");
            change(&mut changed);
            checked(vec![changed]).unwrap_err()
        };
        assert_eq!(checked(vec![card("a"), card("b")]).unwrap().len(), 2);
        assert_eq!(checked(vec![card("a"), card("a")]), Err(Refusal::InvalidId));
        assert_eq!(checked((0..7).map(|n| card(&n.to_string())).collect()), Err(Refusal::TooMany));
        assert_eq!(refused(|card| card.id = "../a".into()), Refusal::InvalidId);
        assert_eq!(refused(|card| card.title = " \n ".into()), Refusal::Empty);
        assert_eq!(refused(|card| card.title = "é".repeat(61)), Refusal::TooLong);
        assert_eq!(refused(|card| card.lines = vec![card.lines[0].clone(); 9]), Refusal::TooMany);
        assert_eq!(refused(|card| card.buttons = vec![card.buttons[0].clone(); 2]), Refusal::InvalidId);
        assert_eq!(refused(|card| card.lines[0].value = "a".repeat(101)), Refusal::TooLong);
    }

    #[test]
    fn a_text_cannot_disturb_its_neighbours() {
        let mut written = card("a");
        written.title = "Volets\u{202e}\nouverts ".into();
        assert_eq!(checked(vec![written]).unwrap()[0].title, "Volets ouverts");
    }
}
