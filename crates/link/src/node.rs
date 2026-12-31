use genkano_model::{DeviceId, Percent};
use serde::Serialize;

/// Un appareil physique. Un interrupteur à deux touches est un seul appareil
/// physique et deux appareils du modèle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    /// Son adresse dans le réseau, qui ne change jamais.
    pub address: String,
    /// Son nom dans le réseau.
    pub name: String,
    /// La marque et le modèle, s'ils sont reconnus.
    pub product: Option<String>,
    /// L'avancement de la reconnaissance.
    pub progress: Progress,
    /// Ce que Genkano en tire.
    pub devices: Vec<DeviceId>,
    /// Ce qui demande de l'attention.
    pub health: Health,
    /// Ce que l'appareil commande dans la maison, s'il est une télécommande.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<Call>,
}

/// Un nom que l'appareil physique appelle, comme `light.salon`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Call {
    /// Le nom écrit dans l'appareil.
    pub name: String,
    /// L'appareil de la maison qui y répond, choisi par un administrateur.
    pub device: Option<DeviceId>,
}

/// L'avancement de la reconnaissance d'un appareil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    /// L'appareil est interrogé.
    Joining,
    /// L'appareil affiche un code, à donner pour le relier.
    NeedsCode,
    /// L'appareil est prêt.
    Ready,
    /// L'appareil a cessé de répondre pendant la reconnaissance.
    Failed,
    /// Ce modèle est inconnu.
    Unsupported,
}

/// La santé d'un appareil physique.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Health {
    /// L'appareil ne donne plus signe de vie.
    pub silent: bool,
    /// Le dernier message d'un appareil muet, en millisecondes depuis l'époque
    /// Unix. Absent s'il n'a rien envoyé depuis le démarrage.
    pub last_heard_ms: Option<u64>,
    /// La charge de sa pile, s'il en a une et qu'il la mesure.
    pub battery: Option<Percent>,
    /// La pile est à changer.
    pub weak_battery: bool,
    /// Le lien radio risque de se couper.
    pub weak_link: bool,
}
