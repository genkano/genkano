//! Les numéros des messages de `api.proto`, ceux que Rusty Home utilise.

pub(crate) const DISCONNECT: u32 = 5;
pub(crate) const DISCONNECTED: u32 = 6;
pub(crate) const PING: u32 = 7;
pub(crate) const PONG: u32 = 8;
pub(crate) const DEVICE_INFO: u32 = 9;
pub(crate) const DEVICE_INFO_ANSWER: u32 = 10;
pub(crate) const LIST_ENTITIES: u32 = 11;
pub(crate) const LIST_DONE: u32 = 19;
pub(crate) const FOLLOW_STATES: u32 = 20;
/// L'appareil veut agir sur la maison.
pub(crate) const FOLLOW_ACTIONS: u32 = 34;
pub(crate) const ACTION: u32 = 35;
pub(crate) const ACTION_ANSWER: u32 = 130;
/// L'appareil veut connaître des valeurs de la maison.
pub(crate) const FOLLOW_IMPORTS: u32 = 38;
pub(crate) const IMPORT: u32 = 39;
pub(crate) const IMPORTED: u32 = 40;
