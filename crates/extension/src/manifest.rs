use std::collections::BTreeSet;

use genkano_link::local::ANNOUNCED;
use genkano_model::{Capability, Command, DeviceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::bluetooth::Nearby;
use crate::cards::clean;
use crate::catalog::step;
use crate::{Account, Address, CardId, Filter, Translations};

const MAX_ID: usize = 50;
const MAX_NAME: usize = 100;
const MAX_VERSION: usize = 30;
const MAX_DESCRIPTION: usize = 300;
const MAX_ADDRESSES: usize = 10;
const MAX_FILTERS: usize = 10;
/// La navigation reste courte.
const MAX_SCREENS: usize = 3;
const MAX_TITLE: usize = 20;
const MAX_PORTS: usize = 4;
/// La règle est de quinze caractères, mais Android TV en utilise seize.
const MAX_SERVICE: usize = 30;
const MAX_MAKER: usize = 30;
/// La section du programme qui contient sa fiche, en JSON.
const SECTION: &str = "genkano:manifest";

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
    /// La description est trop longue.
    #[error("une description a {MAX_DESCRIPTION} caractères au plus")]
    Description,
    /// Trop d'adresses pour être lues avant d'accepter.
    #[error("une extension joint {MAX_ADDRESSES} adresses au plus")]
    TooManyAddresses,
    /// Trop de sujets pour être lus avant d'accepter.
    #[error("une extension utilise {MAX_FILTERS} sujets MQTT au plus")]
    TooManyFilters,
    /// La navigation n'a pas la place.
    #[error(
        "une extension a {MAX_SCREENS} écrans au plus, avec chacun son identifiant et un titre de 1 à {MAX_TITLE} caractères"
    )]
    Screens,
    /// Un genre d'appareils ne se trouverait pas, ou aurait trop de portes ouvertes.
    #[error("des appareils locaux ont un service comme « _nom._tcp », et de 1 à {MAX_PORTS} ports")]
    Local,
    /// Un compte en ligne se relierait mal, ou son jeton partirait ailleurs.
    #[error(
        "un compte a un service, une façon complète de s'y connecter, et un jeton envoyé à des adresses que la fiche demande"
    )]
    Account,
    /// Un navigateur ne pourrait pas rencontrer une caméra là.
    #[error("une caméra se montre chez un site nommé en entier, comme « https://camera.example.com »")]
    Live,
    /// Trop de genres d'appareils, ou aucun.
    #[error("des appareils Bluetooth ont de 1 à 8 fabricants, et ne vont pas avec des appareils du réseau")]
    Bluetooth,
    /// On ne saurait pas quelles maisons peuvent la lancer.
    #[error("l'interface demandée s'écrit en deux nombres, comme 0.12")]
    Needs,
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
        well_named(id).map(Self)
    }
}

/// Un identifiant court, sans danger dans une adresse.
pub(crate) fn well_named(id: String) -> Result<String, InvalidManifest> {
    let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if id.is_empty() || id.len() > MAX_ID || id.starts_with('-') || !id.chars().all(known) {
        return Err(InvalidManifest::Id);
    }
    Ok(id)
}

impl From<ExtensionId> for String {
    fn from(id: ExtensionId) -> Self {
        id.0
    }
}

/// Un genre d'appareils du réseau de la maison, et les ports où leur parler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawLocal")]
pub struct Local {
    service: String,
    ports: BTreeSet<u16>,
    identity: bool,
    // Ce qui suit n'est écrit que s'il est demandé : une version plus ancienne
    // relit ainsi les accords donnés aux autres extensions.
    #[serde(skip_serializing_if = "Option::is_none")]
    maker: Option<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    clear: BTreeSet<u16>,
    #[serde(skip_serializing_if = "is_false")]
    wake: bool,
    #[serde(skip_serializing_if = "is_false")]
    consent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    announced: bool,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde donne une référence")]
fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocal {
    service: String,
    ports: BTreeSet<u16>,
    #[serde(default)]
    identity: bool,
    #[serde(default)]
    maker: Option<String>,
    #[serde(default)]
    clear: BTreeSet<u16>,
    #[serde(default)]
    wake: bool,
    #[serde(default)]
    consent: bool,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    announced: bool,
}

impl TryFrom<RawLocal> for Local {
    type Error = InvalidManifest;

    fn try_from(raw: RawLocal) -> Result<Self, InvalidManifest> {
        let RawLocal { service, ports, identity, maker, clear, wake, consent, model, announced } = raw;
        let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let name = service.strip_prefix('_').and_then(|rest| rest.strip_suffix("._tcp"));
        let named = name.is_some_and(|name| (1..=MAX_SERVICE).contains(&name.len()) && name.chars().all(known));
        let made = [&maker, &model]
            .into_iter()
            .flatten()
            .all(|name| (1..=MAX_MAKER).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric()));
        let all = ports.len() + clear.len();
        let usable = (announced || !ports.is_empty()) && all <= MAX_PORTS && ports.is_disjoint(&clear);
        if !named || !made || !usable || ports.contains(&0) || clear.contains(&0) {
            return Err(InvalidManifest::Local);
        }
        Ok(Self { service, ports, identity, maker, clear, wake, consent, model, announced })
    }
}

impl Local {
    /// Le nom sous lequel ces appareils s'annoncent, comme `_googlecast._tcp`.
    pub fn service(&self) -> &str {
        &self.service
    }

    /// Les seuls ports où leur parler, en TLS.
    pub fn ports(&self) -> &BTreeSet<u16> {
        &self.ports
    }

    /// Les seuls ports où leur parler sans chiffrement.
    pub fn clear(&self) -> &BTreeSet<u16> {
        &self.clear
    }

    /// Ce port est permis, avec ou sans chiffrement.
    pub fn reaches(&self, port: u16) -> bool {
        self.ports.contains(&port) || self.clear.contains(&port) || (self.announced && port == ANNOUNCED)
    }

    /// L'extension joint le port que l'appareil annonce, qui change à chaque
    /// démarrage. Elle y chiffre elle-même ce qu'elle écrit.
    pub fn announced(&self) -> bool {
        self.announced
    }

    /// Le début du modèle, quand d'autres appareils s'annoncent sous le même nom.
    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    /// Le début du nom du fabricant, quand d'autres appareils s'annoncent sous le
    /// même nom. Le port annoncé n'est alors pas un des leurs.
    pub fn maker(&self) -> Option<&str> {
        self.maker.as_deref()
    }

    /// L'extension peut réveiller un appareil en veille.
    pub fn wake(&self) -> bool {
        self.wake
    }

    /// L'appareil demande un accord sur son écran, au lieu d'afficher un code.
    pub fn consent(&self) -> bool {
        self.consent
    }

    /// L'extension leur montre un certificat, toujours le même.
    pub fn identity(&self) -> bool {
        self.identity
    }
}

/// Ce qu'une extension demande, par capacité. Tout le reste lui est caché.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawPermissions")]
pub struct Permissions {
    read: BTreeSet<Capability>,
    control: BTreeSet<Capability>,
    network: BTreeSet<Address>,
    place: bool,
    /// Absents des accords donnés avant l'interface 0.5.
    mqtt: BTreeSet<Filter>,
    provide: bool,
    /// Absent des accords donnés avant l'interface 0.6.
    matter: bool,
    /// Absent des accords donnés avant l'interface 0.7.
    history: bool,
    /// Absent des accords donnés avant l'interface 0.8.
    automation: bool,
    /// Absent des accords donnés avant l'interface 0.9.
    esphome: bool,
    /// Absent des accords donnés avant l'interface 0.10.
    local: Option<Local>,
    /// Absent des accords donnés avant l'interface 0.11.
    tunnel: bool,
    /// Écrit seulement s'il est demandé : une version plus ancienne relit ainsi les
    /// accords donnés aux autres extensions.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<Account>,
    /// De même. Les serveurs où une caméra rencontre un navigateur.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    live: BTreeSet<Address>,
    /// De même.
    #[serde(skip_serializing_if = "Option::is_none")]
    bluetooth: Option<Nearby>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPermissions {
    #[serde(default)]
    read: BTreeSet<Capability>,
    #[serde(default)]
    control: BTreeSet<Capability>,
    #[serde(default)]
    network: BTreeSet<Address>,
    #[serde(default)]
    place: bool,
    #[serde(default)]
    mqtt: BTreeSet<Filter>,
    #[serde(default)]
    provide: bool,
    #[serde(default)]
    matter: bool,
    #[serde(default)]
    history: bool,
    #[serde(default)]
    automation: bool,
    #[serde(default)]
    esphome: bool,
    #[serde(default)]
    local: Option<Local>,
    #[serde(default)]
    tunnel: bool,
    #[serde(default)]
    account: Option<Account>,
    #[serde(default)]
    live: BTreeSet<Address>,
    #[serde(default)]
    bluetooth: Option<Nearby>,
}

impl TryFrom<RawPermissions> for Permissions {
    type Error = InvalidManifest;

    fn try_from(raw: RawPermissions) -> Result<Self, InvalidManifest> {
        let RawPermissions {
            read,
            control,
            network,
            place,
            mqtt,
            provide,
            matter,
            history,
            automation,
            esphome,
            local,
            tunnel,
            account,
            live,
            bluetooth,
        } = raw;
        // Une seule liste d'appareils ajoutés, d'un seul genre.
        if bluetooth.is_some() && local.is_some() {
            return Err(InvalidManifest::Bluetooth);
        }
        if network.len() > MAX_ADDRESSES || live.len() > MAX_ADDRESSES {
            return Err(InvalidManifest::TooManyAddresses);
        }
        if mqtt.len() > MAX_FILTERS {
            return Err(InvalidManifest::TooManyFilters);
        }
        // Les sous-domaines y sont déjà compris, et un navigateur y parle HTTP.
        if !live.iter().all(Address::is_one_site) {
            return Err(InvalidManifest::Live);
        }
        // La personne lit ainsi, parmi les adresses, celles qui reçoivent son jeton.
        if account.as_ref().is_some_and(|account| !account.api().is_subset(&network)) {
            return Err(InvalidManifest::Account);
        }
        match control.iter().find(|capability| !controllable(**capability)) {
            Some(&capability) => Err(InvalidManifest::NotControllable(capability)),
            None => Ok(Self {
                read,
                control,
                network,
                place,
                mqtt,
                provide,
                matter,
                history,
                automation,
                esphome,
                local,
                tunnel,
                account,
                live,
                bluetooth,
            }),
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
        | C::Color
        | C::CoverPosition
        | C::TargetTemperature
        | C::HeatingMode
        | C::Lock
        | C::Playing
        | C::Volume
        | C::Vacuum => true,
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

    /// Les adresses jointes.
    pub fn network(&self) -> &BTreeSet<Address> {
        &self.network
    }

    /// Cette adresse est une de celles jointes.
    pub(crate) fn reaches(&self, asked: &Address) -> bool {
        self.network.iter().any(|accepted| accepted.permits(asked))
    }

    /// L'endroit approximatif de la maison.
    pub fn place(&self) -> bool {
        self.place
    }

    /// Les sujets suivis et publiés sur le courtier MQTT de la maison.
    pub fn mqtt(&self) -> &BTreeSet<Filter> {
        &self.mqtt
    }

    /// Le droit d'apporter ses propres appareils.
    pub fn provide(&self) -> bool {
        self.provide
    }

    /// Le droit de parler au serveur Matter de la maison.
    pub fn matter(&self) -> bool {
        self.matter
    }

    /// Le droit de lire le passé des valeurs lues.
    pub fn history(&self) -> bool {
        self.history
    }

    /// Le droit d'exécuter les automatisations : voir toute la maison et tout commander.
    pub fn automation(&self) -> bool {
        self.automation
    }

    /// Le droit de parler aux appareils ESPHome de la maison.
    pub fn esphome(&self) -> bool {
        self.esphome
    }

    /// Les appareils du réseau de la maison qu'elle sait relier.
    pub fn local(&self) -> Option<&Local> {
        self.local.as_ref()
    }

    /// Les appareils Bluetooth de la maison qu'elle sait relier.
    pub fn bluetooth(&self) -> Option<&Nearby> {
        self.bluetooth.as_ref()
    }

    /// Le droit d'ouvrir la maison à Internet, derrière un second facteur.
    pub fn tunnel(&self) -> bool {
        self.tunnel
    }

    /// Les serveurs où ses caméras rencontrent un navigateur. Vide, elle n'en montre pas.
    pub fn live(&self) -> &BTreeSet<Address> {
        &self.live
    }

    /// Le compte en ligne qu'une personne doit relier.
    pub fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }

    /// Tout ce qui est demandé ici est déjà permis par `other`.
    pub fn within(&self, other: &Self) -> bool {
        self.place <= other.place
            && self.provide <= other.provide
            && self.matter <= other.matter
            && self.history <= other.history
            && self.automation <= other.automation
            && self.esphome <= other.esphome
            && self.tunnel <= other.tunnel
            && (self.local.is_none() || self.local == other.local)
            && self
                .bluetooth
                .as_ref()
                .is_none_or(|own| other.bluetooth.as_ref().is_some_and(|other| own.makers().is_subset(other.makers())))
            && self
                .account
                .as_ref()
                .is_none_or(|own| other.account.as_ref().is_some_and(|other| own.is_granted_by(other)))
            && self.mqtt.is_subset(&other.mqtt)
            && self.read.is_subset(&other.read)
            && self.control.is_subset(&other.control)
            && self.network.is_subset(&other.network)
            && self.live.is_subset(&other.live)
    }
}

/// L'icône d'un écran dans la navigation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenIcon {
    /// Celle de toutes les extensions.
    #[default]
    Extension,
    /// Des barres.
    Energy,
    /// Une courbe.
    History,
}

/// Un écran que l'extension ajoute à la navigation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawScreen")]
pub struct Screen {
    /// Unique dans l'extension.
    pub id: CardId,
    /// Le titre, aussi montré dans la navigation.
    pub title: String,
    /// Son dessin dans la navigation.
    pub icon: ScreenIcon,
    /// L'écran n'apparaît que si un appareil a cette capacité.
    pub needs: Option<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScreen {
    id: CardId,
    title: String,
    #[serde(default)]
    icon: ScreenIcon,
    #[serde(default)]
    needs: Option<Capability>,
}

impl TryFrom<RawScreen> for Screen {
    type Error = InvalidManifest;

    fn try_from(RawScreen { id, title, icon, needs }: RawScreen) -> Result<Self, InvalidManifest> {
        let title = clean(&title);
        if title.is_empty() || title.chars().count() > MAX_TITLE {
            return Err(InvalidManifest::Screens);
        }
        Ok(Self { id, title, icon, needs })
    }
}

/// La fiche d'une extension : qui elle est, et ce qu'elle demande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawManifest")]
pub struct Manifest {
    id: ExtensionId,
    name: String,
    version: String,
    description: String,
    permissions: Permissions,
    screens: Vec<Screen>,
    #[serde(skip_serializing_if = "Option::is_none")]
    needs: Option<String>,
    #[serde(skip_serializing_if = "Translations::is_empty")]
    translations: Translations,
}

/// Ce que cette version ne connaît pas est laissé de côté : une extension plus récente
/// ajoute ainsi à sa fiche sans exiger une mise à jour de Genkano. Ce qui donne un droit
/// est dans `permissions`, où tout nom inconnu est refusé.
#[derive(Deserialize)]
struct RawManifest {
    id: ExtensionId,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    permissions: Permissions,
    #[serde(default)]
    screens: Vec<Screen>,
    #[serde(default)]
    needs: Option<String>,
    #[serde(default)]
    translations: Translations,
}

impl TryFrom<RawManifest> for Manifest {
    type Error = InvalidManifest;

    fn try_from(
        RawManifest { id, name, version, description, permissions, screens, needs, translations }: RawManifest,
    ) -> Result<Self, InvalidManifest> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(InvalidManifest::Name);
        }
        let known = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
        if version.is_empty() || version.len() > MAX_VERSION || !version.chars().all(known) {
            return Err(InvalidManifest::Version);
        }
        let description = description.trim().to_owned();
        if description.chars().count() > MAX_DESCRIPTION || description.chars().any(char::is_control) {
            return Err(InvalidManifest::Description);
        }
        let ids: BTreeSet<_> = screens.iter().map(|screen| &screen.id).collect();
        if screens.len() > MAX_SCREENS || ids.len() < screens.len() {
            return Err(InvalidManifest::Screens);
        }
        if needs.as_deref().is_some_and(|needs| step(needs).is_none()) {
            return Err(InvalidManifest::Needs);
        }
        Ok(Self { id, name, version, description, permissions, screens, needs, translations })
    }
}

impl Manifest {
    /// Lit la fiche écrite dans un programme, sans l'exécuter.
    pub fn within(program: &[u8]) -> Result<Self, String> {
        let mut found = None;
        for part in wasmparser::Parser::new(0).parse_all(program) {
            if let wasmparser::Payload::CustomSection(section) =
                part.map_err(|_| "ce n'est pas un programme WebAssembly")?
                && section.name() == SECTION
                && found.replace(section.data()).is_some()
            {
                return Err("il contient plusieurs fiches".into());
            }
        }
        let written = found.ok_or("il ne contient pas de fiche")?;
        serde_json::from_slice(written).map_err(|error| error.to_string())
    }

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

    /// Ce qu'elle fait, en une phrase, ou rien.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Les écrans qu'elle ajoute à la navigation.
    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    /// La plus ancienne interface qui lui suffit, comme `0.12`. Sans elle, l'hôte
    /// essaie, et refuse l'extension si une fonction lui manque.
    pub fn needs(&self) -> Option<&str> {
        self.needs.as_deref()
    }

    /// Ses textes dans d'autres langues que la sienne.
    pub fn translations(&self) -> &Translations {
        &self.translations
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
    pub(crate) fn includes(&self, device: &DeviceId) -> bool {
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
            (r#""read""#, r#""files""#),
            (r#""read":["temperature"]"#, r#""network":["ftp://a.example"]"#),
            (r#""read":["temperature"]"#, r##""mqtt":["a/#/b"]"##),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._udp","ports":[80]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[0]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[1,2,3,4,5]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp.local","ports":[80]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[80],"clear":[80]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[1,2],"clear":[3,4,5]}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[80],"maker":"a b"}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[],"announced":true,"model":""}"#),
            (r#""read":["temperature"]"#, r#""local":{"service":"_a._tcp","ports":[0],"announced":true}"#),
            (r#""temperature""#, r#""everything""#),
            (r#""permissions""#, r#""screens":[{"id":"a","title":"A"},{"id":"a","title":"B"}],"permissions""#),
            (r#""permissions""#, r#""screens":[{"id":"a","title":"Un titre bien trop long"}],"permissions""#),
        ] {
            let written = WRITTEN.replacen(right, wrong, 1);
            assert!(serde_json::from_str::<Manifest>(&written).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_later_manifest_is_read_but_never_a_later_right() {
        let known: Manifest = serde_json::from_str(WRITTEN).unwrap();
        let later = WRITTEN.replacen(r#""permissions""#, r#""later":{"en":{}},"permissions""#, 1);
        assert_eq!(serde_json::from_str::<Manifest>(&later).unwrap(), known);
        // Un nom inconnu pourrait restreindre un droit : il n'est jamais passé sous silence.
        let account = r#""service":"Essai","own":{"fields":[{"id":"a","label":"A"}]}"#;
        let local = r#""service":"_a._tcp","ports":[80]"#;
        for (right, readable) in [
            (r#""place":true"#.to_owned(), true),
            (r#""later":true"#.to_owned(), false),
            (format!(r#""local":{{{local}}}"#), true),
            (format!(r#""local":{{{local},"later":true}}"#), false),
            (format!(r#""account":{{{account}}}"#), true),
            (format!(r#""account":{{{account},"later":true}}"#), false),
        ] {
            let written = WRITTEN.replacen(r#""read""#, &format!(r#"{right},"read""#), 1);
            assert_eq!(serde_json::from_str::<Manifest>(&written).is_ok(), readable, "{right}");
        }
    }

    #[test]
    fn a_token_only_goes_where_the_manifest_says() {
        let account = r#"{"service":"Essai","authorize":"https://id.example/a","token":"https://id.example/t",
            "client":"moi","scope":"tout","redirect":"https://retour.example/fin","api":["https://api.example"]}"#;
        let read = |network: &str| {
            let permissions = format!(r#"{{"network":[{network}],"account":{account}}}"#);
            serde_json::from_str::<Permissions>(&permissions)
        };
        let asked = read(r#""https://api.example""#).unwrap();
        assert_eq!(asked.account().unwrap().service(), "Essai");
        assert!(read(r#""https://other.example""#).is_err());
        assert!(!asked.within(&Permissions { account: None, ..asked.clone() }));
        assert!(!serde_json::to_string(&Permissions::default()).unwrap().contains("account"));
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
