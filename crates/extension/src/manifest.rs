use std::collections::BTreeSet;

use rusty_home_model::{Capability, Command, DeviceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const MAX_ID: usize = 50;
const MAX_NAME: usize = 100;
const MAX_VERSION: usize = 30;

/// Une fiche d'extension n'est pas valide.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidManifest {
    /// L'identifiant sert de nom de dossier.
    #[error("un identifiant a de 1 à {MAX_ID} lettres minuscules, chiffres ou tirets")]
    Id,
    /// Le nom est vide ou trop long.
    #[error("un nom a de 1 à {MAX_NAME} caractères")]
    Name,
    /// La version est vide ou trop longue.
    #[error("une version a de 1 à {MAX_VERSION} lettres, chiffres, points, tirets ou plus")]
    Version,
    /// Un capteur ne se commande pas.
    #[error("rien ne se commande avec la capacité {0:?}")]
    NotControllable(Capability),
}

/// Identifie une extension.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ExtensionId(String);

impl ExtensionId {
    /// Le texte de l'identifiant.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ExtensionId {
    type Error = InvalidManifest;

    fn try_from(id: String) -> Result<Self, InvalidManifest> {
        let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if id.is_empty() || id.len() > MAX_ID || id.starts_with('-') || !id.chars().all(known) {
            return Err(InvalidManifest::Id);
        }
        Ok(Self(id))
    }
}

impl From<ExtensionId> for String {
    fn from(id: ExtensionId) -> Self {
        id.0
    }
}

/// Ce qu'une extension demande, par capacité. Tout le reste lui est caché.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawPermissions")]
pub struct Permissions {
    read: BTreeSet<Capability>,
    control: BTreeSet<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPermissions {
    #[serde(default)]
    read: BTreeSet<Capability>,
    #[serde(default)]
    control: BTreeSet<Capability>,
}

impl TryFrom<RawPermissions> for Permissions {
    type Error = InvalidManifest;

    fn try_from(RawPermissions { read, control }: RawPermissions) -> Result<Self, InvalidManifest> {
        match control.iter().find(|capability| !controllable(**capability)) {
            Some(&capability) => Err(InvalidManifest::NotControllable(capability)),
            None => Ok(Self { read, control }),
        }
    }
}

/// Une commande existe pour cette capacité.
fn controllable(capability: Capability) -> bool {
    use Capability as C;
    match capability {
        C::Power
        | C::Brightness
        | C::ColorTemperature
        | C::CoverPosition
        | C::TargetTemperature
        | C::HeatingMode
        | C::Lock => true,
        C::Heating
        | C::LockJammed
        | C::Temperature
        | C::Humidity
        | C::Occupancy
        | C::Contact
        | C::Smoke
        | C::CarbonMonoxide
        | C::WaterLeak
        | C::Illuminance
        | C::Consumption
        | C::Battery => false,
    }
}

impl Permissions {
    /// Les capacités lues.
    pub fn read(&self) -> &BTreeSet<Capability> {
        &self.read
    }

    /// Les capacités commandées.
    pub fn control(&self) -> &BTreeSet<Capability> {
        &self.control
    }

    /// Tout ce qui est demandé ici est déjà permis par `other`.
    pub fn within(&self, other: &Self) -> bool {
        self.read.is_subset(&other.read) && self.control.is_subset(&other.control)
    }
}

/// La fiche d'une extension : qui elle est, et ce qu'elle demande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawManifest")]
pub struct Manifest {
    id: ExtensionId,
    name: String,
    version: String,
    permissions: Permissions,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    id: ExtensionId,
    name: String,
    version: String,
    #[serde(default)]
    permissions: Permissions,
}

impl TryFrom<RawManifest> for Manifest {
    type Error = InvalidManifest;

    fn try_from(RawManifest { id, name, version, permissions }: RawManifest) -> Result<Self, InvalidManifest> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(InvalidManifest::Name);
        }
        let known = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
        if version.is_empty() || version.len() > MAX_VERSION || !version.chars().all(known) {
            return Err(InvalidManifest::Version);
        }
        Ok(Self { id, name, version, permissions })
    }
}

impl Manifest {
    /// L'identifiant de l'extension.
    pub fn id(&self) -> &ExtensionId {
        &self.id
    }

    /// Le nom montré à la personne.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// La version de l'extension.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Ce que l'extension demande.
    pub fn permissions(&self) -> &Permissions {
        &self.permissions
    }
}

/// Les appareils confiés à une extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Devices {
    /// Toute la maison, et les appareils ajoutés plus tard.
    All,
    /// Seulement ceux-ci.
    Only(BTreeSet<DeviceId>),
}

/// Ce qu'un administrateur a accepté : des permissions, sur des appareils.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    /// Les permissions acceptées. Une mise à jour qui en demande plus attend un nouvel accord.
    pub permissions: Permissions,
    /// Les appareils concernés.
    pub devices: Devices,
}

impl Grant {
    fn includes(&self, device: &DeviceId) -> bool {
        match &self.devices {
            Devices::All => true,
            Devices::Only(devices) => devices.contains(device),
        }
    }

    /// L'extension peut lire cette valeur.
    pub fn may_read(&self, device: &DeviceId, capability: Capability) -> bool {
        self.includes(device) && self.permissions.read.contains(&capability)
    }

    /// L'extension peut envoyer cette commande.
    pub fn may_send(&self, device: &DeviceId, command: Command) -> bool {
        self.may_control(device, command.target_state().capability())
    }

    /// L'extension sait que l'appareil a cette capacité.
    pub fn may_see(&self, device: &DeviceId, capability: Capability) -> bool {
        self.may_read(device, capability) || self.may_control(device, capability)
    }

    fn may_control(&self, device: &DeviceId, capability: Capability) -> bool {
        self.includes(device) && self.permissions.control.contains(&capability)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRITTEN: &str = r#"{"id":"eco-chauffage","name":"Éco","version":"1.0.0",
        "permissions":{"read":["temperature"],"control":["target_temperature"]}}"#;

    #[test]
    fn a_manifest_is_checked() {
        let manifest: Manifest = serde_json::from_str(WRITTEN).unwrap();
        assert_eq!(manifest.id().as_str(), "eco-chauffage");
        for (right, wrong) in [
            ("eco-chauffage", "../eco"),
            ("eco-chauffage", ""),
            ("Éco", " "),
            ("1.0.0", "1 0"),
            (r#"["target_temperature"]"#, r#"["temperature"]"#),
            (r#""read""#, r#""network""#),
            (r#""temperature""#, r#""everything""#),
        ] {
            let written = WRITTEN.replacen(right, wrong, 1);
            assert!(serde_json::from_str::<Manifest>(&written).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_grant_covers_only_what_was_accepted() {
        let manifest: Manifest = serde_json::from_str(WRITTEN).unwrap();
        let [salon, chambre] = ["salon", "chambre"].map(|id| DeviceId::new(id).unwrap());
        let grant =
            Grant { permissions: manifest.permissions().clone(), devices: Devices::Only([salon.clone()].into()) };
        assert!(grant.may_read(&salon, Capability::Temperature));
        assert!(!grant.may_read(&chambre, Capability::Temperature));
        assert!(!grant.may_read(&salon, Capability::Occupancy));
        assert!(!grant.may_send(&salon, Command::SetLock(false)));
        // Commander ne donne pas la valeur actuelle.
        assert!(!grant.may_read(&salon, Capability::TargetTemperature));
        assert!(grant.may_see(&salon, Capability::TargetTemperature));

        assert!(manifest.permissions().within(&grant.permissions));
        assert!(!manifest.permissions().within(&Permissions::default()));
    }
}
