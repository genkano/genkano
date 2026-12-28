//! Traduit les gestes d'un bouton Matter vers les mots que Zigbee emploie déjà.

use std::collections::BTreeSet;

use serde_json::Value;

/// Le groupe de fonctions des boutons.
pub(crate) const SWITCH: u32 = 59;

const LATCHING: u64 = 1;
const RELEASE: u64 = 1 << 2;
const LONG: u64 = 1 << 3;
const MULTI: u64 = 1 << 4;

/// Les noms des appuis répétés, à partir d'un seul.
const PRESSES: [&str; 5] = ["single", "double", "triple", "quadruple", "many"];

/// Les gestes qu'un bouton annonce, selon ses fonctions.
pub(crate) fn gestures(features: u64, most_presses: u64) -> BTreeSet<&'static str> {
    if features & LATCHING != 0 {
        return BTreeSet::from(["toggle"]);
    }
    let presses = if features & MULTI != 0 { usize::try_from(most_presses).unwrap_or(usize::MAX) } else { 1 };
    let mut gestures: BTreeSet<_> = PRESSES.into_iter().take(presses.max(1)).collect();
    if features & LONG != 0 {
        gestures.extend(["hold", "release"]);
    }
    gestures
}

/// Le geste d'un événement. Les étapes intermédiaires n'en sont pas un : un
/// appui double n'annonce pas d'abord un appui simple.
pub(crate) fn gesture(features: u64, event: u64, data: &Value) -> Option<&'static str> {
    match event {
        0 => Some("toggle"),
        1 if features & (RELEASE | MULTI) == 0 => Some("single"),
        2 => Some("hold"),
        3 if features & MULTI == 0 => Some("single"),
        4 => Some("release"),
        6 => {
            let presses = usize::try_from(data.get("totalNumberOfPressesCounted")?.as_u64()?).ok()?;
            // Zéro veut dire que le geste a été abandonné.
            PRESSES.get(presses.checked_sub(1)?.min(PRESSES.len() - 1)).copied()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_press_is_announced_once() {
        let full = 0b11110;
        assert_eq!(gestures(full, 2), BTreeSet::from(["single", "double", "hold", "release"]));
        let done = |presses: u64| gesture(full, 6, &json!({"totalNumberOfPressesCounted": presses}));
        assert_eq!([done(0), done(1), done(2), done(9)], [None, Some("single"), Some("double"), Some("many")]);
        assert_eq!([gesture(full, 1, &Value::Null), gesture(full, 3, &Value::Null)], [None, None]);
        assert_eq!(gesture(0b00010, 1, &Value::Null), Some("single"));
        assert_eq!(gesture(0b00110, 3, &Value::Null), Some("single"));
    }
}
