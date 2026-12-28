//! Une automatisation créée par l'API pilote la maison simulée.
#![allow(clippy::unwrap_used)]

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::SinkExt;
use rusty_home_server::{Api, router, simulate};
use serde_json::{Value, json};
use support::{Socket, http, open, wait_for};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

async fn send(socket: &mut Socket, device: &str, command: &str, value: Value) {
    let request = json!({"device": device, "command": command, "value": value});
    socket.send(Message::text(request.to_string())).await.unwrap();
}

/// Attend que l'appareil soit allumé ou éteint.
async fn power(socket: &mut Socket, device: &str, on: bool) {
    let expected = json!({"capability": "power", "value": on});
    wait_for(socket, |message| message["event"]["device"] == device && message["event"]["data"] == expected).await;
}

#[tokio::test]
async fn a_lamp_follows_another_then_goes_out() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let api = Api { hub: simulate().unwrap(), accounts: None, encrypted: false };
    let app = router(api, Path::new("absent")).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut socket = open(&url, "").await.unwrap();

    let (source, target) = ("bureau.plafonnier", "bureau.lampadaire");
    let is_on = |on| json!({"comparison": "equal", "capability": "power", "value": on});
    for device in [source, target] {
        send(&mut socket, device, "set_power", json!(true)).await;
        send(&mut socket, device, "set_power", json!(false)).await;
        power(&mut socket, device, false).await;
    }
    let automation = json!({
        "name": "Le lampadaire suit",
        "triggers": [{"on": "state", "device": source, "test": is_on(true)}],
        "conditions": [{"if": "state", "device": target, "test": is_on(false)}],
        "actions": [
            {"do": "command", "device": target, "command": "set_power", "value": true},
            {"do": "wait", "seconds": 1},
            {"do": "command", "device": target, "command": "set_power", "value": false}
        ]
    });
    assert_eq!(http(&url, "POST", "automations", "", &automation).await.0, 201);
    assert_eq!(http(&url, "POST", "automations", "", &json!({"name": "vide"})).await.0, 422);
    assert_eq!(http(&url, "PUT", "automations/9", "", &automation).await.0, 404);

    send(&mut socket, source, "set_power", json!(true)).await;
    power(&mut socket, target, true).await;
    let lit = Instant::now();
    power(&mut socket, target, false).await;
    assert!(lit.elapsed() > Duration::from_millis(500), "{:?}", lit.elapsed());
    assert_eq!(http(&url, "DELETE", "automations/1", "", &json!(null)).await.0, 204);
    assert_eq!(http(&url, "DELETE", "automations/1", "", &json!(null)).await.0, 404);
}
