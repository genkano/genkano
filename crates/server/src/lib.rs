//! Serveur de Rusty Home : garde l'état de la maison et le partage en direct.

mod api;
mod hub;
mod source;

pub use api::router;
pub use hub::Hub;
pub use source::{simulate, zigbee};
