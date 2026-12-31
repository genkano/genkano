//! Le début d'une connexion, commun à toutes : se présenter, savoir à qui on
//! parle, et répondre aux messages qui la gardent ouverte.

use crate::protocol::{DEVICE_INFO, DEVICE_INFO_ANSWER, DISCONNECT, DISCONNECTED, PING, PONG};
use crate::wire::{Writer, fields};

/// Le numéro du message par lequel l'appareil se présente.
pub const HELLO_ANSWER: u32 = 2;
/// La réponse à [`login`]. Un appareil récent n'en donne pas.
pub const LOGIN_ANSWER: u32 = 4;
/// Le numéro de la fiche de l'appareil, lue par [`identity`].
pub const IDENTITY: u32 = DEVICE_INFO_ANSWER;

/// La version de l'API que Rusty Home comprend.
const MAJOR: u32 = 1;
const MINOR: u32 = 10;

/// Un message : son numéro et son contenu.
pub type Message = (u32, Vec<u8>);

/// Le premier message.
pub fn hello() -> Message {
    (1, Writer::default().text(1, "Rusty Home").number(2, MAJOR).number(3, MINOR).done())
}

/// Demandé par les appareils d'avant 2026, même sans mot de passe.
pub fn login() -> Message {
    (3, Vec::new())
}

/// L'appareil parle une version de l'API que Rusty Home comprend.
pub fn speaks_our_language(hello: &[u8]) -> bool {
    let fields = fields(hello).unwrap_or_default();
    fields.iter().find(|(field, _)| *field == 1).is_some_and(|(_, major)| major.number() == u64::from(MAJOR))
}

/// L'appareil refuse, car il demande un mot de passe.
pub fn wants_password(login: &[u8]) -> bool {
    fields(login).unwrap_or_default().iter().any(|(field, value)| *field == 1 && value.is_true())
}

/// Demande la fiche de l'appareil.
pub fn who_are_you() -> Message {
    (DEVICE_INFO, Vec::new())
}

/// L'adresse matérielle, qui ne change jamais, et le nom de l'appareil.
pub fn identity(info: &[u8]) -> Option<(String, String)> {
    let fields = fields(info)?;
    let text = |wanted| fields.iter().find(|(field, _)| *field == wanted).map(|(_, value)| value.text());
    let address = text(3)?.to_ascii_lowercase();
    let pairs = address.split(':').filter(|pair| pair.len() == 2 && pair.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if address.len() != 17 || pairs.count() != 6 {
        return None;
    }
    let name = text(13).filter(|name| !name.is_empty()).or_else(|| text(2)).unwrap_or_default();
    Some((address, name))
}

/// Vérifie que l'appareil est encore là.
pub fn ping() -> Message {
    (PING, Vec::new())
}

/// Annonce à l'appareil que Rusty Home s'en va.
pub fn goodbye() -> Message {
    (DISCONNECT, Vec::new())
}

/// Ce que la connexion fait elle-même d'un message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upkeep {
    /// Il est pour l'extension.
    Pass,
    /// Rien à faire : il prouve seulement que l'appareil est là.
    Alive,
    /// Il faut répondre ceci.
    Reply(Message),
    /// L'appareil s'en va, après cette réponse.
    Leave(Message),
}

/// Trie un message reçu.
pub fn upkeep(kind: u32) -> Upkeep {
    match kind {
        PING => Upkeep::Reply((PONG, Vec::new())),
        PONG | HELLO_ANSWER | LOGIN_ANSWER => Upkeep::Alive,
        DISCONNECT => Upkeep::Leave((DISCONNECTED, Vec::new())),
        _ => Upkeep::Pass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_known_by_its_address() {
        let info = |mac| Writer::default().text(2, "ecran-salon").text(3, mac).text(13, "Écran").done();
        let known = Some(("7c:9e:bd:00:11:22".to_owned(), "Écran".to_owned()));
        assert_eq!(identity(&info("7C:9E:BD:00:11:22")), known);
        for wrong in ["", "7c9ebd001122", "../../../../../../x", "7c:9e:bd:00:11:zz", "7c:9e:bd:00:11:2"] {
            assert_eq!(identity(&info(wrong)), None, "{wrong}");
        }
    }
}
