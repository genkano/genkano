//! Les Apple TV de la maison.
//!
//! Tout ce qui comprend leur télécommande est dans `crates/apple-tv`, sans
//! réseau ni WebAssembly : ce fichier la relie à la maison.

use genkano_apple_tv::Controller;
use genkano_kit::{Event, Extension, extension, local, saved};

struct AppleTv(Controller);

extension!(AppleTv, "manifest.json");

impl Extension for AppleTv {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::new(&saved())))
    }

    fn handle(&mut self, event: Event) {
        local::handle(&mut self.0, event);
    }
}
