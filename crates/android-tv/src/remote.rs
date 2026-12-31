//! La télécommande : des touches dans un sens, l'état dans l'autre.

use genkano_link::wire::Writer;

use crate::frame::{field, written};

/// Le port où un téléviseur écoute les télécommandes déjà associées.
pub const PORT: u16 = 6466;

/// Garder la connexion, appuyer sur des touches, connaître l'alimentation et le
/// volume. Le clavier est laissé de côté : certains téléviseurs affichent alors
/// un message à chaque champ de texte.
const FEATURES: u64 = 1 | 2 | 32 | 64;
const SHORT_PRESS: u32 = 3;

/// Une touche, avec son numéro dans Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Home = 3,
    Back = 4,
    VolumeUp = 24,
    VolumeDown = 25,
    Power = 26,
    PlayPause = 85,
    Mute = 164,
}

/// Le volume, dans les crans du téléviseur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Volume {
    pub(crate) level: u32,
    pub(crate) max: u32,
    pub(crate) muted: bool,
}

/// Ce que le téléviseur dit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heard {
    /// Il se présente, et attend cette réponse.
    Hello {
        product: String,
        features: u64,
        reply: Vec<u8>,
    },
    /// Il attend cette réponse.
    Reply(Vec<u8>),
    /// Il est allumé, ou en veille.
    On(bool),
    Volume(Volume),
    /// Rien qui nous concerne.
    Nothing,
}

/// Lit un message. `features` est ce qui a été convenu.
pub(crate) fn heard(bytes: &[u8], features: u64) -> Heard {
    let inside = |outer| field(bytes, outer).map(|value| value.bytes());
    let number = |message, inner| field(message, inner).map(|value| value.number()).unwrap_or_default();
    if let Some(hello) = inside(1) {
        let info = field(hello, 2).map(|value| value.bytes()).unwrap_or_default();
        let text = |inner| field(info, inner).map(|value| value.text().trim().to_owned()).unwrap_or_default();
        let (model, vendor) = (text(1), text(2));
        // Bien des modèles commencent déjà par la marque.
        let product = if model.starts_with(&vendor) { model } else { format!("{vendor} {model}") };
        let features = number(hello, 1) & FEATURES;
        let own = Writer::default().number(3, 1_u32).text(4, "1").text(5, "atvremote").text(6, "1.0.0").done();
        let reply = Writer::default().number(1, features).bytes(2, &own).done();
        return Heard::Hello { product, features, reply: message(1, &reply) };
    }
    if inside(2).is_some() {
        return Heard::Reply(message(2, &Writer::default().number(1, features).done()));
    }
    if let Some(ping) = inside(8) {
        return Heard::Reply(message(9, &Writer::default().number(1, number(ping, 1)).done()));
    }
    if let Some(start) = inside(40) {
        return Heard::On(number(start, 1) != 0);
    }
    if let Some(volume) = inside(50) {
        let short = |inner| u32::try_from(number(volume, inner)).unwrap_or(u32::MAX);
        return Heard::Volume(Volume { max: short(6), level: short(7), muted: number(volume, 8) != 0 });
    }
    Heard::Nothing
}

/// Un appui bref sur une touche.
pub(crate) fn press(key: Key) -> Vec<u8> {
    message(10, &Writer::default().number(1, key as u32).number(2, SHORT_PRESS).done())
}

fn message(field: u32, content: &[u8]) -> Vec<u8> {
    written(&Writer::default().bytes(field, content).done())
}
