//! Écrire une extension de Genkano en Rust.
//!
//! Une extension est une valeur : [`Extension::start`] la crée, puis
//! [`Extension::handle`] reçoit chaque évènement permis. La macro [`extension!`]
//! la relie à la maison, avec sa fiche.
//!
//! ```
//! use genkano_kit::{Event, Extension, State, home, log};
//!
//! struct Lamp;
//!
//! impl Extension for Lamp {
//!     fn start() -> Result<Self, String> {
//!         log::info(&format!("{} appareils", home::devices().len()));
//!         Ok(Self)
//!     }
//!
//!     fn handle(&mut self, event: Event) {
//!         if let Event::StateChanged(change) = event
//!             && let State::Occupancy(true) = change.state
//!         {
//!             log::info("Quelqu'un est là");
//!         }
//!     }
//! }
//! # fn main() {}
//! ```

// Les chemins générés nomment ce crate, y compris ici.
extern crate self as genkano_kit;

/// L'interface complète, générée depuis `crates/extension/wit/extension.wit`.
#[allow(missing_docs, clippy::too_many_arguments)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../crates/extension/wit",
        pub_export_macro: true,
        export_macro_name: "connect",
        default_bindings_module: "genkano_kit::bindings",
        runtime_path: "::genkano_kit::wit_bindgen::rt",
    });
}

#[doc(hidden)]
pub use wit_bindgen;

pub use bindings::genkano::extension::types::{
    Adjustment, Answer, Ask, Candidate, Capability, Color, Command, ControlValue, Device, Entry, EsphomeLink,
    EsphomeMessage, Event, Exposure, Header, Heating, Linking, Message, Order, Pairing, Peer, PeerData, PeerLine,
    PeerOpened, Press, Removal, Renaming, RequestFailure, Response, Room, Setting, SignIn, Signal, Signaling,
    SocketData, State, StateChange, Tap, Viewing, Visit, Wish,
};

/// Le chemin que `convert.rs` attend, ici comme dans l'hôte.
#[cfg(feature = "model")]
mod interface {
    pub(crate) use crate::bindings::genkano::extension::{provider, types};
}

#[cfg(feature = "model")]
#[path = "../../../crates/extension/src/convert.rs"]
mod convert;
#[cfg(feature = "model")]
pub mod local;
#[cfg(feature = "model")]
mod model;

/// Ce que l'extension montre. Un appui sur un bouton arrive dans
/// [`Event::Tapped`](crate::Event::Tapped).
pub mod cards {
    pub use crate::bindings::genkano::extension::cards::{Button, Card, Line, Refusal, show};

    /// Une ligne simple. Un texte trop long est coupé.
    pub fn line(label: &str, value: &str) -> Line {
        let short = |text: &str, most| text.chars().take(most).collect();
        Line { label: short(label, 40), value: short(value, 100), important: false }
    }
}

/// La maison, limitée à ce qui a été accepté.
pub mod home {
    pub use crate::bindings::genkano::extension::home::{Coordinates, Refusal, devices, place, send, states};
}

/// Le compte en ligne que la fiche demande, relié par un administrateur. Avec `own`,
/// l'extension mène la connexion : elle commence par
/// [`Event::Linking`](crate::Event::Linking), et chaque étape se dit avec
/// [`step`](account::step).
pub mod account {
    pub use crate::bindings::genkano::extension::account::{Stage, Standing, expired, state, step};
}

/// Des octets vers un serveur d'Internet, limités aux adresses `tls://` de la fiche. La
/// suite arrive dans [`Event::SocketOpened`](crate::Event::SocketOpened),
/// [`Event::SocketData`](crate::Event::SocketData) et
/// [`Event::SocketClosed`](crate::Event::SocketClosed). Le MQTT d'un service est dans
/// `genkano_link::mqtt`.
pub mod sockets {
    pub use crate::bindings::genkano::extension::sockets::{Identity, Refusal, close, open, send};
}

/// Le réseau, limité aux adresses de la fiche. Les réponses arrivent dans
/// [`Event::Answered`](crate::Event::Answered), comme les messages d'une connexion
/// ouverte avec [`connect`](network::connect).
pub mod network {
    pub use crate::bindings::genkano::extension::network::{Method, Refusal, Request, close, connect, fetch, send};

    /// Demande une page et rend le numéro de la demande.
    pub fn get(url: &str) -> Result<u32, Refusal> {
        fetch(&Request { method: Method::Get, url: url.into(), headers: Vec::new(), body: Vec::new() })
    }
}

/// Les appareils que l'extension apporte. Les commandes arrivent dans
/// [`Event::Ordered`](crate::Event::Ordered), et les demandes sur le réseau dans
/// [`Event::Asked`](crate::Event::Asked).
pub mod provider {
    pub use crate::bindings::genkano::extension::provider::{
        Availability, Call, Failure, Health, Network, Node, Offered, Progress, Refusal, Report, Thermostat, answer,
        describe, failed, offer, reachable, sent, tell,
    };
}

/// Les réglages propres à ses appareils, que l'extension décrit et que Genkano montre.
/// Un changement arrive dans [`Event::Adjusted`](crate::Event::Adjusted).
pub mod controls {
    pub use crate::bindings::genkano::extension::controls::{
        Choice, Control, Panel, Range, Reading, Refusal, Shape, failed, offer, sent, tell,
    };
}

/// Le plan que l'extension dessine pour un de ses appareils, et les repères qui y bougent.
pub mod maps {
    pub use crate::bindings::genkano::extension::maps::{Mark, Plan, Point, Refusal, Sign, Zone, offer, place};
}

/// Le courtier MQTT de la maison, limité aux sujets de la fiche. Les messages
/// arrivent dans [`Event::Message`](crate::Event::Message), après
/// [`Event::Broker`](crate::Event::Broker).
pub mod mqtt {
    pub use crate::bindings::genkano::extension::mqtt::{Refusal, publish, subscribe};
}

/// Le serveur Matter de la maison. Ses messages arrivent dans
/// [`Event::MatterMessage`](crate::Event::MatterMessage), après
/// [`Event::Matter`](crate::Event::Matter).
pub mod matter {
    pub use crate::bindings::genkano::extension::matter::{Refusal, send};
}

/// Les appareils ESPHome de la maison. Leur liste arrive dans
/// [`Event::EsphomeBoards`](crate::Event::EsphomeBoards), puis leurs messages dans
/// [`Event::EsphomeMessage`](crate::Event::EsphomeMessage).
pub mod esphome {
    pub use crate::bindings::genkano::extension::esphome::{Refusal, send};
}

/// Les appareils du réseau de la maison, avec la permission `local`. Leur liste
/// arrive dans [`Event::Peers`](crate::Event::Peers). Chaque connexion s'ouvre
/// avec [`open`](peers::open).
pub mod peers {
    pub use crate::bindings::genkano::extension::peers::{Refusal, close, identity, open, send, wake};
}

/// Les appareils Bluetooth de la maison, avec la permission `bluetooth`. Leur liste
/// arrive dans [`Event::Peers`](crate::Event::Peers), et chaque réponse dans
/// [`Event::BluetoothAnswered`](crate::Event::BluetoothAnswered).
pub mod bluetooth {
    pub use crate::bindings::genkano::extension::bluetooth::{Refusal, close, open, read, write};
}

/// L'accès depuis Internet, avec la permission `tunnel`. Chaque demande arrive
/// dans [`Event::Exposing`](crate::Event::Exposing), et attend
/// [`opened`](tunnel::opened) ou [`failed`](tunnel::failed).
pub mod tunnel {
    pub use crate::bindings::genkano::extension::tunnel::{Failure, Route, failed, opened};
}

/// Les caméras montrées en direct, avec la permission `live`. Chaque demande arrive
/// dans [`Event::Watched`](crate::Event::Watched), et attend [`ready`](live::ready) ou
/// [`failed`](live::failed). Le navigateur parle ensuite par
/// [`Event::Signaled`](crate::Event::Signaled), et la caméra par [`tell`](live::tell).
pub mod live {
    pub use crate::bindings::genkano::extension::live::{IceServer, Refusal, failed, offer, ready, tell};
}

/// Les automatisations de la maison, avec la permission `automation`. Les
/// nouvelles arrivent dans [`Event::Automation`](crate::Event::Automation).
pub mod automation {
    pub use crate::bindings::genkano::extension::automation::{Refusal, tell, wake_in_ms};
}

/// Le passé des mesures, avec la permission `history`.
pub mod history {
    pub use crate::bindings::genkano::extension::history::{Point, Refusal, Used, energy, measures};
}

/// L'heure locale : WebAssembly ne connaît que l'heure universelle.
pub mod clock {
    pub use crate::bindings::genkano::extension::clock::{Moment, day_start, local};
}

/// Les écrans de la fiche. Chaque visite arrive dans
/// [`Event::Visited`](crate::Event::Visited), et attend [`answer`](screens::answer).
pub mod screens {
    pub use crate::bindings::genkano::extension::screens::{
        Arrangement, Bar, Bars, Choice, Content, Control, Curve, Figure, LiveTotal, One, Page, Point, Ranking, Refusal,
        Removal, Section, Share, Steps, Unit, answer,
    };
    use crate::{Setting, Visit};

    /// Un réglage à changer. Vide, il revient au départ.
    pub fn set(name: &str, value: &str) -> Setting {
        Setting { name: name.into(), value: value.into() }
    }

    /// Le réglage d'une visite, ou un texte vide.
    pub fn chosen<'a>(visit: &'a Visit, name: &str) -> &'a str {
        visit.settings.iter().find(|setting| setting.name == name).map_or("", |setting| &setting.value)
    }

    /// La langue de l'écran qui regarde. Une phrase s'écrit dans les deux langues
    /// au même endroit : `language.say("Durée", "Period")`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Language {
        /// Le français, sauf demande contraire.
        French,
        /// L'anglais.
        English,
    }

    impl Language {
        /// La langue de la personne qui visite l'écran.
        pub fn of(visit: &Visit) -> Self {
            if chosen(visit, "language") == "en" { Self::English } else { Self::French }
        }

        /// Le texte de cette langue.
        pub fn say<T>(self, french: T, english: T) -> T {
            match self {
                Self::French => french,
                Self::English => english,
            }
        }
    }

    /// Un choix possible, sans groupe.
    pub fn one(value: &str, label: &str) -> One {
        One { value: value.into(), label: label.into(), group: None }
    }
}

/// Le journal de Genkano.
pub mod log {
    use crate::bindings::genkano::extension::host::{Level, log};

    /// Écrit une information.
    pub fn info(message: &str) {
        log(Level::Info, message);
    }

    /// Écrit un avertissement.
    pub fn warning(message: &str) {
        log(Level::Warning, message);
    }

    /// Écrit une erreur.
    pub fn error(message: &str) {
        log(Level::Error, message);
    }
}

pub use bindings::genkano::extension::host::{save, saved, wake_in};

/// Une extension en marche.
pub trait Extension: Sized {
    /// Prépare l'extension. Une erreur est montrée à la personne, et l'essai
    /// recommence plus tard.
    fn start() -> Result<Self, String>;

    /// Reçoit un évènement. Il faut répondre en moins de 2 secondes : pour
    /// attendre, demander un réveil avec [`wake_in`].
    fn handle(&mut self, event: Event);
}

/// Relie une extension à la maison. Le second argument est le chemin de sa
/// fiche, à partir du dossier de `Cargo.toml`.
#[macro_export]
macro_rules! extension {
    ($extension:ty, $manifest:literal) => {
        const _: () = {
            const WRITTEN: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $manifest));

            #[cfg_attr(target_family = "wasm", unsafe(link_section = "genkano:manifest"))]
            #[used]
            static MANIFEST: [u8; WRITTEN.len()] = *include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $manifest));

            thread_local! {
                static RUNNING: ::std::cell::RefCell<Option<$extension>> = const { ::std::cell::RefCell::new(None) };
            }

            struct Connected;

            impl $crate::bindings::Guest for Connected {
                fn start() -> Result<(), String> {
                    let started = <$extension as $crate::Extension>::start()?;
                    RUNNING.set(Some(started));
                    Ok(())
                }

                fn handle(event: $crate::Event) {
                    RUNNING.with_borrow_mut(|running| {
                        if let Some(running) = running {
                            $crate::Extension::handle(running, event);
                        }
                    });
                }
            }

    $crate::bindings::connect!(Connected with_types_in $crate::bindings);
        };
    };
}
