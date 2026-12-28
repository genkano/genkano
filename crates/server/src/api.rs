//! L'interface web et sa connexion en direct, version 1.

use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, put};
use rusty_home_model::{Command, DeviceId, Plan};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, interval, timeout};
use tower_http::services::ServeDir;

use crate::Hub;
use crate::hub::{PlanRefused, rejected};

/// Une commande tient largement dans cette taille.
const MAX_REQUEST: usize = 4 * 1024;
const PING: Duration = Duration::from_secs(20);
/// Sans aucun message pendant ce temps, l'interface est partie.
const SILENCE: Duration = Duration::from_secs(50);
const SEND: Duration = Duration::from_secs(10);

/// Une commande venue de l'interface.
#[derive(Deserialize)]
struct Request {
    device: DeviceId,
    #[serde(flatten)]
    command: Command,
}

/// Un plan dessiné dans l'interface.
#[derive(Deserialize)]
struct NewPlan {
    /// Le numéro du plan modifié.
    revision: u32,
    #[serde(flatten)]
    plan: Plan,
}

/// Les adresses du serveur. `interface` est le dossier de l'interface compilée.
pub fn router(hub: Arc<Hub>, interface: &Path) -> Router {
    Router::new()
        .route("/api/v1/live", get(live))
        .route("/api/v1/plan", put(save_plan))
        .route("/api/{*path}", any(StatusCode::NOT_FOUND))
        .with_state(hub)
        .fallback_service(ServeDir::new(interface))
}

async fn live(State(hub): State<Arc<Hub>>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    if !same_site(&headers) {
        return (StatusCode::FORBIDDEN, "Cette page ne peut pas piloter la maison.").into_response();
    }
    upgrade.max_message_size(MAX_REQUEST).on_upgrade(move |socket| serve(hub, socket))
}

async fn save_plan(State(hub): State<Arc<Hub>>, headers: HeaderMap, body: Bytes) -> Response {
    if !same_site(&headers) {
        return (StatusCode::FORBIDDEN, "Cette page ne peut pas modifier la maison.").into_response();
    }
    let NewPlan { revision, plan } = match serde_json::from_slice(&body) {
        Ok(new) => new,
        Err(error) => {
            return (StatusCode::UNPROCESSABLE_ENTITY, format!("Plan refusé : {error}.")).into_response();
        }
    };
    match hub.set_plan(revision, plan).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused @ PlanRefused::Outdated) => (StatusCode::CONFLICT, refused.to_string()).into_response(),
        Err(refused @ PlanRefused::Store(_)) => {
            tracing::error!(error = ?refused, "plan non enregistré");
            (StatusCode::INTERNAL_SERVER_ERROR, refused.to_string()).into_response()
        }
    }
}

/// Refuse les autres sites ouverts dans le même navigateur.
///
/// Un navigateur laisse n'importe quelle page ouvrir une WebSocket locale, et un
/// site peut faire pointer son propre nom vers la maison : le nom compte aussi.
fn same_site(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let Some(host) = text(header::HOST).and_then(|host| host.parse::<Authority>().ok()) else { return false };
    let same_origin = match text(header::ORIGIN) {
        // Seul un navigateur envoie son origine.
        None => true,
        Some(origin) => origin.split_once("://").is_some_and(|(_, origin)| origin.eq_ignore_ascii_case(host.as_str())),
    };
    same_origin && is_local(host.host())
}

/// Un nom qu'un site public ne peut pas posséder.
fn is_local(host: &str) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');
    address.parse::<IpAddr>().is_ok() || !host.contains('.') || host.to_ascii_lowercase().ends_with(".local")
}

async fn serve(hub: Arc<Hub>, mut socket: WebSocket) {
    let (snapshot, mut messages) = hub.subscribe();
    if send(&mut socket, Message::Text(snapshot)).await.is_err() {
        return;
    }
    let mut ping = interval(PING);
    let mut heard = Instant::now();
    loop {
        let reply = tokio::select! {
            message = messages.recv() => match message {
                Ok(message) => Message::Text(message),
                // Trop de retard : l'état complet remplace les messages perdus.
                Err(RecvError::Lagged(_)) => {
                    let (snapshot, fresh) = hub.subscribe();
                    messages = fresh;
                    Message::Text(snapshot)
                }
                Err(RecvError::Closed) => return,
            },
            request = socket.recv() => {
                let Some(Ok(request)) = request else { return };
                heard = Instant::now();
                match request {
                    Message::Text(text) => match handle(&hub, &text).await {
                        Ok(()) => continue,
                        Err(refusal) => Message::Text(refusal),
                    },
                    Message::Close(_) => return,
                    _ => continue,
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE {
                    return;
                }
                Message::Ping(Default::default())
            }
        };
        if send(&mut socket, reply).await.is_err() {
            return;
        }
    }
}

async fn send(socket: &mut WebSocket, message: Message) -> Result<(), ()> {
    match timeout(SEND, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

async fn handle(hub: &Hub, text: &str) -> Result<(), Utf8Bytes> {
    let Request { device, command } =
        serde_json::from_str(text).map_err(|error| rejected(&format!("commande illisible : {error}")))?;
    hub.command(device, command).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(host: &str, origin: Option<&str>) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        same_site(&headers)
    }

    #[test]
    fn only_the_local_interface_may_connect() {
        assert!(allowed("localhost:8420", Some("http://localhost:8420")));
        assert!(allowed("192.168.1.20:8420", Some("http://192.168.1.20:8420")));
        assert!(allowed("[::1]:8420", Some("http://[::1]:8420")));
        assert!(allowed("maison.local", Some("http://maison.local")));
        assert!(allowed("localhost:8420", None));
        assert!(!allowed("localhost:8420", Some("https://pirate.example")));
        assert!(!allowed("localhost:8420", Some("http://localhost:9000")));
        assert!(!allowed("localhost:8420", Some("null")));
        assert!(!allowed("pirate.example:8420", Some("http://pirate.example:8420")));
    }
}
