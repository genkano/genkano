//! Les téléviseurs Android TV et Google TV de la maison.
//!
//! Tout ce qui comprend leur télécommande est dans `crates/android-tv`, sans
//! réseau ni WebAssembly : ce fichier la relie à la maison.

use genkano_android_tv::Controller;
use genkano_kit::{Event, Extension, extension, local, peers, saved};

struct AndroidTv(Controller);

extension!(AndroidTv, "manifest.json");

impl Extension for AndroidTv {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::new(&saved(), peers::identity())))
    }

    fn handle(&mut self, event: Event) {
        local::handle(&mut self.0, event);
    }
}
