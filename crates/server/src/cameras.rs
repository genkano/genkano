//! Met un navigateur en relation avec une caméra (`/api/v1/devices/{id}/live`).
//!
//! Seuls passent ici les quelques messages qui les présentent l'un à l'autre. L'image va
//! ensuite directement de la caméra au navigateur, et Genkano n'en garde rien.

use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket};
use genkano_extension::{IceServer, Signal, WatchError, Watcher};
use genkano_model::DeviceId;
use serde::Serialize;
use tokio::sync::Semaphore;
use tokio::time::{Instant, interval};

use crate::api::{PING, SILENCE, Visitor, revoked, send, still_open};
use crate::hub::Hub;

/// Personnes qui regardent à la fois, toutes caméras confondues.
static PLACES: Semaphore = Semaphore::const_new(12);
/// L'offre d'un navigateur fait quelques kilo-octets.
pub(crate) const MAX_SIGNAL: usize = 64 * 1024;

/// Ce que l'interface apprend. Écrit aussi dans `model.ts`.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Told<'a> {
    /// La caméra attend une offre.
    Ready {
        ice_servers: &'a [IceServer],
    },
    Failed {
        reason: String,
    },
}

fn written(told: &impl Serialize) -> Option<Message> {
    serde_json::to_string(told).ok().map(|text| Message::Text(text.into()))
}

impl Hub {
    /// De quoi voir un appareil, si c'est une caméra.
    pub(crate) fn watcher(&self, device: &DeviceId) -> Option<Watcher> {
        let source = {
            let world = self.world();
            world.is_camera(device).then(|| world.source(device).cloned())??
        };
        self.extensions.watcher(&source)
    }
}

/// Suit une personne qui regarde une caméra, jusqu'à son départ.
pub(crate) async fn show(hub: Arc<Hub>, visitor: Visitor, device: DeviceId, mut socket: WebSocket) {
    if let Err(error) = meet(&hub, visitor, &device, &mut socket).await
        && let Some(message) = written(&Told::Failed { reason: error.to_string() })
    {
        let _ = send(&mut socket, message).await;
    }
    let _ = send(&mut socket, Message::Close(None)).await;
}

async fn meet(hub: &Hub, visitor: Visitor, device: &DeviceId, socket: &mut WebSocket) -> Result<(), WatchError> {
    let busy = || WatchError::Refused("trop de caméras sont regardées en même temps".into());
    let _place = PLACES.try_acquire().map_err(|_| busy())?;
    let mut revocations = visitor.revocations();
    // La session a pu se fermer pendant l'ouverture de cette connexion.
    if !still_open(&visitor).await {
        return Ok(());
    }
    let watcher = hub.watcher(device).ok_or(WatchError::Stopped)?;
    let mut call = tokio::select! {
        call = watcher.watch(device) => call?,
        // Partie avant l'image : rien d'autre ne s'écrit avant que la caméra soit prête.
        _ = socket.recv() => return Ok(()),
    };
    let Some(ready) = written(&Told::Ready { ice_servers: call.servers() }) else { return Ok(()) };
    if send(socket, ready).await.is_err() {
        return Ok(());
    }
    let mut ping = interval(PING);
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            // Après la coupure, l'image continue sans cette connexion.
            signal = call.next() => match signal.as_ref().and_then(written) {
                Some(message) => message,
                None => return Ok(()),
            },
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return Ok(()) };
                heard = Instant::now();
                match message {
                    Message::Text(text) => {
                        let Ok(signal) = serde_json::from_str::<Signal>(&text) else {
                            return Err(WatchError::Unreachable);
                        };
                        if !call.send(signal).await {
                            return Err(WatchError::Unreachable);
                        }
                        continue;
                    }
                    Message::Close(_) => return Ok(()),
                    _ => continue,
                }
            }
            () = revoked(&mut revocations) => {
                if !still_open(&visitor).await {
                    return Ok(());
                }
                continue;
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE {
                    return Ok(());
                }
                Message::Ping(Default::default())
            }
        };
        if send(socket, message).await.is_err() {
            return Ok(());
        }
    }
}
