//! Relie et commande un téléviseur Samsung à partir de 2018, comme le fait sa
//! télécommande sur téléphone, sans compte Samsung.
//!
//! Le téléviseur demande une seule fois un accord sur son écran, puis donne un
//! jeton qui le rappelle. Trois portes servent : la télécommande (WebSocket, en
//! TLS), l'état (HTTP) et le son (`UPnP`). Rien ici ne touche au réseau :
//! l'extension transmet, le contrôleur comprend.

mod controller;
mod http;
mod remote;
mod socket;
mod sound;
mod status;

pub use controller::Controller;

/// Le port de la télécommande, en TLS.
pub const REMOTE_PORT: u16 = 8002;
/// Le port qui dit si le téléviseur est allumé, sans chiffrement.
pub const STATUS_PORT: u16 = 8001;
/// Le port du son, sans chiffrement.
pub const SOUND_PORT: u16 = 9197;
