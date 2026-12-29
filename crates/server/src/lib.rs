//! Serveur de Rusty Home : garde l'état de la maison et le partage en direct.

mod accounts;
mod api;
mod automations;
mod backups;
mod boards;
mod energy;
mod extensions;
mod history;
mod hub;
mod source;
mod store;
mod tls;

pub use accounts::Accounts;
pub use api::{Api, router};
pub use backups::{Backups, back_up_nightly, finish_restore};
pub use hub::Hub;
pub use source::{real, simulate};
pub use store::{Store, StoreError, private_file};
pub use tls::{Certificate, own_certificate};
