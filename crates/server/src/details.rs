//! Les informations d'un appareil que les écrans peuvent ne pas montrer.

use std::collections::BTreeSet;

use genkano_model::Capability;
use serde::{Deserialize, Serialize};

/// Le dernier appui sur un bouton.
const ACTION: &str = "action";
/// Devant l'identifiant d'un réglage décrit par une extension.
const CONTROL: &str = "control:";
/// Assez pour tout identifiant de réglage, en octets.
const MAX_LENGTH: usize = 300;
/// Informations masquées d'un seul appareil.
const MAX_DETAILS: usize = 200;

/// Une information, par son nom : `battery`, `action`, ou `control:suction`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Detail(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum InvalidDetail {
    #[error("l'information {0} est inconnue")]
    Unknown(String),
    /// Sans elle, l'appareil ne se commanderait plus : autant le masquer en entier.
    #[error("l'information {0} est la commande principale de l'appareil")]
    Essential(String),
    #[error("{MAX_DETAILS} informations au plus se masquent")]
    TooMany,
}

/// Aussi dans `ui/src/lib/details.ts`.
fn is_essential(capability: Capability) -> bool {
    use Capability::{Brightness, CoverPosition, Lock, Playing, Power, TargetTemperature, Vacuum, Volume};
    matches!(capability, Power | Brightness | CoverPosition | TargetTemperature | Lock | Playing | Volume | Vacuum)
}

impl TryFrom<String> for Detail {
    type Error = InvalidDetail;

    fn try_from(name: String) -> Result<Self, InvalidDetail> {
        let control = name.strip_prefix(CONTROL).is_some_and(|id| !id.is_empty() && name.len() <= MAX_LENGTH);
        if control || name == ACTION {
            return Ok(Self(name));
        }
        match serde_json::from_value::<Capability>(name.as_str().into()) {
            Ok(capability) if is_essential(capability) => Err(InvalidDetail::Essential(name)),
            Ok(_) => Ok(Self(name)),
            Err(_) => Err(InvalidDetail::Unknown(name.chars().take(MAX_LENGTH).collect())),
        }
    }
}

impl From<Detail> for String {
    fn from(detail: Detail) -> Self {
        detail.0
    }
}

/// Les informations masquées d'un appareil, en nombre raisonnable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeSet<Detail>")]
pub(crate) struct Details(BTreeSet<Detail>);

impl TryFrom<BTreeSet<Detail>> for Details {
    type Error = InvalidDetail;

    fn try_from(details: BTreeSet<Detail>) -> Result<Self, InvalidDetail> {
        if details.len() > MAX_DETAILS { Err(InvalidDetail::TooMany) } else { Ok(Self(details)) }
    }
}

impl Details {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secondary_information_can_be_hidden() {
        let read = |json: &str| serde_json::from_str::<Details>(json);
        for good in [r#"["action","battery","control:suction"]"#, r#"["color","heating"]"#, "[]"] {
            assert_eq!(serde_json::to_string(&read(good).unwrap()).unwrap(), good);
        }
        for bad in [r#"["power"]"#, r#"["lock"]"#, r#"["control:"]"#, r#"["autre"]"#] {
            assert!(read(bad).is_err(), "{bad}");
        }
        let long = format!(r#"["control:{}"]"#, "a".repeat(MAX_LENGTH));
        assert!(read(&long).is_err());
        let many: Vec<_> = (0..=MAX_DETAILS).map(|n| format!("control:{n}")).collect();
        assert!(read(&serde_json::to_string(&many).unwrap()).is_err());
    }
}
