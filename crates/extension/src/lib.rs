//! Exécute les extensions WebAssembly de Genkano.
//!
//! Une extension ne voit que ce qu'un administrateur a accepté : ni fichier, ni
//! variable du serveur, et seulement les adresses permises. Sa mémoire et son temps sont comptés. Si elle
//! tombe, elle seule est relancée. Son interface est dans `wit/extension.wit`.

mod account;
mod bluetooth;
mod cards;
mod catalog;
mod clock;
mod convert;
mod esphome;
mod form;
mod kept;
mod linking;
mod live;
mod manifest;
mod matter;
mod mqtt;
mod named;
mod network;
mod peers;
mod provider;
mod runtime;
mod screens;
mod signature;
mod sockets;
mod stream;
mod supervisor;
mod translations;
mod tunnel;

/// Le chemin que `convert.rs` attend, ici comme dans le kit.
mod interface {
    pub(crate) use crate::runtime::bindings::genkano::extension::{provider, types};
}

pub use account::{Account, Keeper, LinkError, LinkedAccount, Linking, Tokens};
pub use bluetooth::{Bluetooth, BluetoothFound, BluetoothSetup, Nearby};
pub use cards::{Card, CardId};
pub use catalog::{Badge, INTERFACE, InvalidOffer, Offer, Shelves, Version, publish, shelves};
pub use esphome::{
    ESPHOME_PORT, EsphomeBoard, EsphomeBoards, EsphomeError, EsphomeFound, EsphomeIdentity, EsphomeKey, InvalidKey,
    MAX_BOARDS, esphome_found, esphome_identity,
};
pub use genkano_esphome::bluetooth::BluetoothAddress;
pub use kept::{Kept, compile};
pub use linking::{LinkStep, LinkSteps, Linker};
pub use live::{Call, Candidate, IceServer, Signal, WatchError};
pub use manifest::{Devices, ExtensionId, Grant, InvalidManifest, Local, Manifest, Permissions, Screen, ScreenIcon};
pub use matter::MatterServer;
pub use mqtt::{Broker, Filter, InvalidFilter};
pub use network::{Address, InvalidAddress, at_home, download, download_within};
pub use peers::{MAX_PEERS, Peer, PeerFound, PeerIdentity, Peers, PeersSetup, peer_answers, peers_found};
pub use provider::Courier;
pub use runtime::{
    Failure, Gathered, HistoryError, House, LoadError, MAX_PROGRAM, Measure, Program, Refusal, Rules, Runtime,
    SeenDevice, SeenRoom, Unreadable, Used,
};
pub use screens::{Page, Settings};
pub use signature::{Author, SigningKey};
pub use supervisor::{Exposer, Extension, Health, Setup, Visitor, Watcher};
pub use translations::{InvalidTranslations, Phrases, Translations};
pub use tunnel::{Exposure, ExposureError, Hostname, InvalidHostname, Route, TunnelSecret};
