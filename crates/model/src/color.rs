use serde::{Deserialize, Serialize};

use crate::{Hue, Percent};

/// L'écart de teinte ou d'intensité qu'un appareil introduit en arrondissant.
const NEAR: u16 = 8;
/// Sous cette intensité, la teinte ne se voit plus.
const PALE: u8 = 10;

/// La couleur d'une lampe, sans sa luminosité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    /// La teinte sur le cercle des couleurs : 0 est rouge, 120 vert, 240 bleu.
    pub hue: Hue,
    /// L'intensité : 0 est blanc, 100 est une couleur pure.
    pub saturation: Percent,
}

impl Color {
    /// Le blanc. Une lampe qui passe au blanc l'annonce ainsi : sa dernière
    /// couleur n'éclaire plus.
    pub const WHITE: Self = Self { hue: Hue::MIN, saturation: Percent::MIN };

    /// La couleur de ces proportions de rouge, de vert et de bleu. Leur force
    /// commune, qui est une luminosité, est oubliée. Le noir n'a pas de couleur.
    pub fn from_rgb([red, green, blue]: [f64; 3]) -> Option<Self> {
        let most = red.max(green).max(blue);
        let spread = most - red.min(green).min(blue);
        if most <= 0.0 || ![red, green, blue].iter().all(|part| part.is_finite() && *part >= 0.0) {
            return None;
        }
        let sixth = if spread == 0.0 {
            0.0
        } else if most == red {
            (green - blue) / spread
        } else if most == green {
            2.0 + (blue - red) / spread
        } else {
            4.0 + (red - green) / spread
        };
        let hue = (sixth * 60.0).round().rem_euclid(360.0) as i64;
        let saturation = (spread / most * 100.0).round() as i64;
        Some(Self { hue: Hue::try_from(hue).ok()?, saturation: Percent::try_from(saturation).ok()? })
    }

    /// Les proportions de rouge, de vert et de bleu. La plus forte vaut 1.
    pub fn to_rgb(self) -> [f64; 3] {
        let saturation = f64::from(self.saturation.get()) / 100.0;
        [5.0, 3.0, 1.0].map(|shift| {
            let place = (shift + f64::from(self.hue.get()) / 60.0) % 6.0;
            1.0 - saturation * place.min(4.0 - place).clamp(0.0, 1.0)
        })
    }

    /// Les deux couleurs sont la même, aux arrondis d'un appareil près.
    pub fn is_near(self, other: Self) -> bool {
        let apart = self.hue.get().abs_diff(other.hue.get());
        let pale = self.saturation.get().max(other.saturation.get()) <= PALE;
        (pale || apart.min(360 - apart) <= NEAR)
            && u16::from(self.saturation.get().abs_diff(other.saturation.get())) <= NEAR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(hue: u16, saturation: u8) -> Color {
        Color { hue: Hue::new(hue).unwrap(), saturation: Percent::new(saturation).unwrap() }
    }

    #[test]
    fn every_color_survives_the_round_trip() {
        assert_eq!(color(0, 100).to_rgb(), [1.0, 0.0, 0.0]);
        assert_eq!(color(120, 100).to_rgb(), [0.0, 1.0, 0.0]);
        assert_eq!(color(240, 50).to_rgb(), [0.5, 0.5, 1.0]);
        for hue in 0..360 {
            for saturation in 1..=100 {
                let known = color(hue, saturation);
                assert_eq!(Color::from_rgb(known.to_rgb().map(|part| part * 0.3)), Some(known));
            }
        }
    }

    #[test]
    fn strange_lights_have_no_color() {
        for wrong in [[0.0; 3], [f64::NAN; 3], [1.0, f64::NAN, 0.0], [f64::INFINITY, 0.0, 0.0], [1.0, -1.0, 0.0]] {
            assert_eq!(Color::from_rgb(wrong), None, "{wrong:?}");
        }
        assert_eq!(Color::from_rgb([0.4; 3]), Some(color(0, 0)));
    }

    #[test]
    fn rounding_is_not_another_color() {
        assert!(color(359, 80).is_near(color(1, 82)));
        assert!(color(20, 2).is_near(color(200, 0)));
        assert!(!color(20, 80).is_near(color(40, 80)));
        assert!(!color(20, 80).is_near(color(20, 60)));
    }

    #[test]
    fn json_is_checked_too() {
        let read = |json| serde_json::from_str::<Color>(json);
        assert_eq!(read(r#"{"hue":200,"saturation":40}"#).unwrap(), color(200, 40));
        assert!(read(r#"{"hue":360,"saturation":40}"#).is_err());
        assert!(read(r#"{"hue":20,"saturation":101}"#).is_err());
    }
}
