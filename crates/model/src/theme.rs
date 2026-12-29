use serde::{Deserialize, Serialize};

use crate::{Hue, LightHue, Percent};

/// L'apparence de la maison, la même sur tous les écrans.
///
/// L'interface en tire toutes ses couleurs. Elle garde leur clarté : le texte
/// se lit quel que soit le thème.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// La teinte des fonds, des murs et des textes.
    pub hue: Hue,
    /// L'intensité de cette teinte : à 0, la maison est grise.
    pub vividness: Percent,
    /// La teinte des pièces allumées.
    pub light: LightHue,
    /// La forme des coins des boutons et des panneaux.
    pub corners: Corners,
}

/// La forme des coins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    /// Presque droits.
    Square,
    /// Adoucis, comme à l'origine.
    Soft,
    /// Ronds.
    Round,
}

impl Default for Theme {
    /// Le thème d'origine, Lilas.
    fn default() -> Self {
        Self { hue: Hue::LILAC, vividness: Percent::MAX, light: LightHue::GOLD, corners: Corners::Soft }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_checked() {
        let written = r#"{"hue":285,"vividness":100,"light":90,"corners":"soft"}"#;
        assert_eq!(serde_json::to_string(&Theme::default()).unwrap(), written);
        assert_eq!(serde_json::from_str::<Theme>(written).unwrap(), Theme::default());
        for wrong in [("285", "360"), ("90", "200"), ("100", "101"), ("soft", "sharp"), ("\"hue\"", "\"teinte\"")] {
            assert!(serde_json::from_str::<Theme>(&written.replace(wrong.0, wrong.1)).is_err(), "{wrong:?}");
        }
    }
}
