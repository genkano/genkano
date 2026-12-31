//! Serveur de Rusty Home : garde l'état de la maison et le partage en direct.

mod accounts;
mod api;
mod automations;
mod backups;
mod boards;
mod energy;
mod esphome;
mod extensions;
mod history;
mod hub;
mod offers;
mod source;
mod store;
mod tls;
mod updates;

pub use accounts::Accounts;
pub use api::{Api, router};
pub use backups::{Backups, back_up_nightly, finish_restore};
pub use extensions::Site;
pub use hub::Hub;
pub use offers::{STORE, look_in_store_daily};
pub use rusty_home_extension::{Address, Broker, Kept, MatterServer, compile};
pub use source::{real, simulate};
pub use store::{Store, StoreError, private_file};
pub use tls::{Certificate, own_certificate};
pub use updates::{Updates, look_daily};
