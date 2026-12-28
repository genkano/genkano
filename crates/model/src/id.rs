use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Un identifiant ne peut pas être vide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("un identifiant ne peut pas être vide")]
pub struct EmptyId;

macro_rules! text_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// Crée l'identifiant, sauf si le texte est vide.
            pub fn new(id: impl Into<String>) -> Result<Self, EmptyId> {
                let id = id.into();
                if id.trim().is_empty() { Err(EmptyId) } else { Ok(Self(id)) }
            }

            /// Le texte de l'identifiant.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = EmptyId;

            fn try_from(id: String) -> Result<Self, EmptyId> {
                Self::new(id)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

text_id!(
    /// Identifie un étage.
    FloorId
);
text_id!(
    /// Identifie une pièce, unique dans toute la maison.
    RoomId
);
text_id!(
    /// Identifie un appareil.
    DeviceId
);

/// Identifie une commande.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandId(pub u64);
