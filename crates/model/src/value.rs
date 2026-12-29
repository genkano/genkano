use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Une valeur est hors des bornes de son type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{value} est hors de l'intervalle {min} à {max}")]
pub struct OutOfRange {
    value: i64,
    min: i64,
    max: i64,
}

macro_rules! bounded {
    ($(#[$doc:meta])* $name:ident($inner:ty), $min:literal..=$max:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "i64")]
        pub struct $name($inner);

        impl $name {
            /// La plus petite valeur permise.
            pub const MIN: Self = Self($min);
            /// La plus grande valeur permise.
            pub const MAX: Self = Self($max);

            /// Crée la valeur si elle respecte les bornes.
            pub fn new(value: $inner) -> Result<Self, OutOfRange> {
                Self::try_from(i64::from(value))
            }

            /// La valeur brute, dans l'unité du type.
            pub const fn get(self) -> $inner {
                self.0
            }
        }

        impl TryFrom<i64> for $name {
            type Error = OutOfRange;

            fn try_from(value: i64) -> Result<Self, OutOfRange> {
                let error = OutOfRange { value, min: $min, max: $max };
                if !($min..=$max).contains(&value) {
                    return Err(error);
                }
                <$inner>::try_from(value).map(Self).map_err(|_| error)
            }
        }
    };
}

bounded!(
    /// Un pourcentage entier.
    Percent(u8),
    0..=100
);
bounded!(
    /// Une température de couleur, en mireds : 153 est froid, 500 est chaud.
    Mired(u16),
    153..=500
);
bounded!(
    /// Une température, en dixièmes de degré Celsius : 214 vaut 21,4 °C.
    Celsius(i16),
    -500..=1000
);
bounded!(
    /// Une puissance, en watts.
    Watts(u16),
    0..=20000
);

bounded!(
    /// Un éclairement, en lux. Le plein soleil en donne environ 100 000.
    Lux(u32),
    0..=200000
);
bounded!(
    /// Une teinte sur le cercle des couleurs, en degrés.
    Hue(u16),
    0..=359
);
bounded!(
    /// La teinte de la lumière, en degrés : 40 est ambrée, 90 dorée, 140 tilleul.
    /// Hors de ces bornes, une pièce allumée se confondrait avec une pièce éteinte.
    LightHue(u16),
    40..=140
);

impl Hue {
    /// La teinte du thème d'origine.
    pub const LILAC: Self = Self(285);
}

impl LightHue {
    /// La lumière du thème d'origine.
    pub const GOLD: Self = Self(90);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_are_inclusive() {
        assert_eq!(Percent::new(0), Ok(Percent::MIN));
        assert_eq!(Percent::new(100), Ok(Percent::MAX));
        assert!(Percent::new(101).is_err());
        assert!(Mired::new(152).is_err());
        assert!(Celsius::new(-501).is_err());
    }

    #[test]
    fn json_is_checked_too() {
        assert_eq!(serde_json::from_str::<Percent>("42").unwrap().get(), 42);
        assert!(serde_json::from_str::<Percent>("140").is_err());
        assert!(serde_json::from_str::<Percent>("-1").is_err());
        assert_eq!(serde_json::to_string(&Percent::MAX).unwrap(), "100");
    }
}
