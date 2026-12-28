//! Une interface se connecte au serveur et pilote la maison simulée.
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rusty_home_server::{Accounts, Api, Store, router, simulate};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn start() -> String {
    start_with(None).await
}

async fn start_with(accounts: Option<Arc<Accounts>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let api = Api { hub: simulate().unwrap(), accounts, encrypted: false };
    let app = router(api, Path::new("absent")).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Envoie une requête HTTP simple et rend l'état et le cookie reçus.
async fn http(url: &str, method: &str, path: &str, cookie: &str, body: &Value) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = url.trim_start_matches("ws://").split('/').next().unwrap();
    let body = body.to_string();
    let mut stream = TcpStream::connect(host).await.unwrap();
    let request = format!(
        "{method} /api/v1/{path} HTTP/1.1\r\nhost: {host}\r\ncookie: {cookie}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response.split(' ').nth(1).unwrap().parse().unwrap();
    let cookie = response.lines().find_map(|line| line.strip_prefix("set-cookie: ")).unwrap_or_default();
    (status, cookie.split(';').next().unwrap().to_owned())
}

async fn open(url: &str, cookie: &str) -> Result<Socket, Error> {
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("cookie", cookie.parse().unwrap());
    connect_async(request).await.map(|(socket, _)| socket)
}

#[tokio::test]
async fn accounts_protect_the_home() {
    let accounts = Arc::new(Accounts::new(Arc::new(Store::open(":memory:".as_ref()).unwrap())).unwrap());
    let code = accounts.setup_code().await.unwrap().unwrap().to_owned();
    let url = start_with(Some(accounts)).await;
    assert!(matches!(open(&url, "").await, Err(Error::Http(response)) if response.status() == 401));

    let setup = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (status, admin) = http(&url, "POST", "setup", "", &setup).await;
    assert_eq!(status, 204);
    assert!(open(&url, &admin).await.is_ok());

    let bob = json!({"name": "Bob", "password": "autre secret", "role": "member"});
    assert_eq!(http(&url, "POST", "accounts", "", &bob).await.0, 401);
    assert_eq!(http(&url, "POST", "accounts", &admin, &bob).await.0, 201);
    let (_, member) = http(&url, "POST", "session", "", &bob).await;
    let plan = json!({"revision": 0, "floors": [], "placements": {}});
    for (method, path, body) in [("PUT", "plan", &plan), ("POST", "accounts", &bob), ("GET", "accounts", &bob)] {
        assert_eq!(http(&url, method, path, &member, body).await.0, 403, "{method} {path}");
    }
    assert_eq!(http(&url, "DELETE", "accounts/2", &member, &json!(null)).await.0, 403);
    let history = "history?device=a&capability=temperature&period=day";
    assert_eq!(http(&url, "GET", history, "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "GET", history, &member, &json!(null)).await.0, 200);
    assert_eq!(http(&url, "GET", "history?device=a&capability=lock&period=day", &member, &json!(null)).await.0, 422);

    // Supprimer un compte coupe sa connexion en direct, sans toucher aux autres.
    let mut socket = open(&url, &member).await.unwrap();
    let mut other = open(&url, &admin).await.unwrap();
    assert_eq!(http(&url, "DELETE", "accounts/2", &admin, &json!(null)).await.0, 204);
    let closed = async { while matches!(socket.next().await, Some(Ok(message)) if !message.is_close()) {} };
    timeout(Duration::from_secs(5), closed).await.unwrap();
    assert!(open(&url, &member).await.is_err());
    wait_for(&mut other, |message| message["type"] == "event").await;
    assert_eq!(http(&url, "PUT", "plan", &admin, &plan).await.0, 204);
}

async fn wait_for(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    let search = async {
        loop {
            if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                let message = serde_json::from_str(&text).unwrap();
                if wanted(&message) {
                    return message;
                }
            }
        }
    };
    timeout(Duration::from_secs(5), search).await.unwrap()
}

#[tokio::test]
async fn every_interface_sees_a_command() {
    let url = start().await;
    let (mut first, _) = connect_async(&url).await.unwrap();
    let (mut second, _) = connect_async(&url).await.unwrap();
    let snapshot = wait_for(&mut first, |message| message["type"] == "snapshot").await;
    let states = snapshot["states"]["salon.plafonnier"].as_array().unwrap();
    let on = states.iter().find(|state| state["capability"] == "power").unwrap()["value"].as_bool().unwrap();

    let request = json!({"device": "salon.plafonnier", "command": "set_power", "value": !on});
    first.send(Message::text(request.to_string())).await.unwrap();
    for socket in [&mut first, &mut second] {
        let is_lamp = |message: &Value| message["event"]["device"] == "salon.plafonnier";
        let changed = wait_for(socket, |message| is_lamp(message) && message["event"]["event"] == "state_changed");
        assert_eq!(changed.await["event"]["data"]["value"], !on);
        wait_for(socket, |message| is_lamp(message) && message["event"]["data"]["status"]["status"] == "confirmed")
            .await;
    }
}

#[tokio::test]
async fn an_unreadable_command_is_refused_without_closing() {
    let (mut socket, _) = connect_async(start().await).await.unwrap();
    for request in ["{", r#"{"device":"salon.plafonnier","command":"set_brightness","value":140}"#] {
        socket.send(Message::text(request)).await.unwrap();
        wait_for(&mut socket, |message| message["type"] == "rejected").await;
    }
}

#[tokio::test]
async fn another_site_cannot_connect() {
    let mut request = start().await.into_client_request().unwrap();
    request.headers_mut().insert("origin", "https://pirate.example".parse().unwrap());
    let refused = connect_async(request).await;
    assert!(matches!(refused, Err(Error::Http(response)) if response.status() == 403));
}
