//! Les téléviseurs Samsung de la maison.
//!
//! Tout ce qui comprend leur télécommande est dans `crates/samsung-tv`, sans
//! réseau ni WebAssembly : ce fichier la relie à la maison.

use genkano_kit::{Event, Extension, extension, local, saved};
use genkano_samsung_tv::Controller;

struct SamsungTv(Controller);

extension!(SamsungTv, "manifest.json");

impl Extension for SamsungTv {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::new(&saved())))
    }

    fn handle(&mut self, event: Event) {
        local::handle(&mut self.0, event);
    }
}
