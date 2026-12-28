//! Une interface se connecte au serveur et pilote la maison simulée.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rusty_home_server::{router, simulate};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn start() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let app = router(simulate().unwrap(), Path::new("absent"));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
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
