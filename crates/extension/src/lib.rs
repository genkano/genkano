//! Exécute les extensions WebAssembly de Rusty Home.
//!
//! Une extension ne voit que ce qu'un administrateur a accepté : ni fichier, ni
//! réseau, ni variable du serveur. Sa mémoire et son temps sont comptés. Si elle
//! tombe, elle seule est relancée. Son interface est dans `wit/extension.wit`.

mod convert;
mod manifest;
mod runtime;
mod supervisor;

pub use manifest::{Devices, ExtensionId, Grant, InvalidManifest, Manifest, Permissions};
pub use runtime::{Failure, House, LoadError, Program, Refusal, Runtime, SeenDevice};
pub use supervisor::{Extension, Health};
