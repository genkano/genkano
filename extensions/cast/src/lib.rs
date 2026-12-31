//! Les appareils Google Cast de la maison : Chromecast, téléviseurs, enceintes.
//!
//! Tout ce qui comprend Google Cast est dans `crates/cast`, sans réseau ni
//! WebAssembly : ce fichier le relie à la maison.

use genkano_cast::Controller;
use genkano_kit::{Event, Extension, extension, local};

struct Cast(Controller);

extension!(Cast, "manifest.json");

impl Extension for Cast {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::default()))
    }

    fn handle(&mut self, event: Event) {
        local::handle(&mut self.0, event);
    }
}
