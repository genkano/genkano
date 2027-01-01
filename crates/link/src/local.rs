//! Ce que partagent les extensions qui parlent directement à des appareils du
//! réseau de la maison, comme un téléviseur.

use genkano_model::{Command, Device, DeviceId, State};

use crate::{Network, Request, RequestError};

/// Un appareil ajouté par un administrateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Il ne change jamais.
    pub id: String,
    /// Le nom donné par la personne, ou par l'appareil.
    pub name: String,
}

/// Le port que l'appareil annonce en ce moment sur le réseau, quand il change à
/// chaque démarrage. L'hôte le cherche avant de s'y connecter.
pub const ANNOUNCED: u16 = 0;

/// Une connexion à un appareil.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Line {
    /// L'appareil.
    pub peer: String,
    /// Le port, ou [`ANNOUNCED`].
    pub port: u16,
}

/// Une carte à montrer sur l'accueil. Un texte trop long est coupé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Son identifiant.
    pub id: String,
    /// Son titre.
    pub title: String,
    /// Le nom et la valeur de chaque ligne.
    pub lines: Vec<(String, String)>,
    /// L'identifiant et le texte de chaque bouton.
    pub buttons: Vec<(&'static str, &'static str)>,
}

/// Ce qu'il faut faire après un évènement, dans cet ordre.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// La liste des appareils est connue.
    Online(bool),
    /// La liste complète des appareils.
    Devices(Vec<Device>),
    /// Les appareils physiques ont changé.
    Network(Network),
    /// La valeur donnée par un appareil, même si elle est déjà connue : elle
    /// confirme peut-être une commande.
    State(DeviceId, State),
    /// L'appareil est joignable, ou non.
    Available(DeviceId, bool),
    /// Ouvre une connexion.
    Open(Line),
    /// Ferme une connexion.
    Close(Line),
    /// Envoie des octets.
    Send(Line, Vec<u8>),
    /// Réveille l'appareil dont la carte réseau porte cette adresse matérielle.
    Wake(String, [u8; 6]),
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande ne peut pas partir, ou l'appareil l'a refusée.
    Failed(u64, String),
    /// La réponse à une demande sur le réseau.
    Answer(u64, Result<(), RequestError>),
    /// Remplace les cartes.
    Cards(Vec<Card>),
    /// Ce que rend [`Controller::saved`] a changé.
    Save,
    /// À écrire dans le journal.
    Warning(String),
}

/// Suit des appareils à partir de ce qu'ils envoient, sans réseau ni horloge.
pub trait Controller {
    /// La liste des appareils, au départ puis à chaque changement.
    fn peers(&mut self, peers: Vec<Peer>, now_ms: u64) -> Vec<Output>;
    /// Une connexion est ouverte. Le certificat est vide si l'appareil n'a pas
    /// prouvé que c'est le sien.
    fn opened(&mut self, line: &Line, certificate: &[u8], now_ms: u64) -> Vec<Output>;
    /// Une connexion ne s'est pas ouverte, ou s'est coupée.
    fn closed(&mut self, line: &Line, now_ms: u64) -> Vec<Output>;
    /// Un bout de ce que l'appareil envoie.
    fn received(&mut self, line: &Line, data: &[u8], now_ms: u64) -> Vec<Output>;
    /// Une commande de la maison.
    fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output>;
    /// Une demande d'un administrateur. Par défaut, il n'y en a aucune : l'hôte
    /// ajoute et retire lui-même les appareils.
    fn request(&mut self, ask: u64, _request: Request, _now_ms: u64) -> Vec<Output> {
        vec![Output::Answer(ask, Err(RequestError::Refused))]
    }
    /// Un appui sur le bouton d'une carte.
    fn tapped(&mut self, card: &str, button: &str) -> Vec<Output>;
    /// Du temps a passé.
    fn timer(&mut self, now_ms: u64) -> Vec<Output>;
    /// Quand appeler [`timer`](Self::timer), s'il le faut.
    fn wake_ms(&self) -> Option<u64>;
    /// Ce qui doit survivre à un redémarrage.
    fn saved(&self) -> Vec<u8> {
        Vec::new()
    }
}

/// L'attente entre deux essais, plus longue après chaque échec.
#[derive(Debug, Clone, Copy)]
pub struct Retry(u64);

impl Default for Retry {
    fn default() -> Self {
        Self(Self::FIRST_MS)
    }
}

impl Retry {
    const FIRST_MS: u64 = 2_000;
    /// Un téléviseur rallumé revient en moins d'une minute.
    const LONGEST_MS: u64 = 60_000;

    /// Quand essayer encore.
    pub fn next(&mut self, now_ms: u64) -> u64 {
        let at = now_ms.saturating_add(self.0);
        self.0 = (self.0 * 2).min(Self::LONGEST_MS);
        at
    }
}
