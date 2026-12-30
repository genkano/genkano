//! Une automatisation créée par l'API pilote la maison simulée.
#![allow(clippy::unwrap_used)]

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::SinkExt;
use rusty_home_server::{Accounts, Api, Site, Store, router, simulate};
use serde_json::{Value, json};
use support::{Socket, http, open, wait_for};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

async fn start(accounts: Option<Arc<Accounts>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let api = Api { hub: simulate(Site::default()).unwrap(), accounts, backups: None, encrypted: false };
    let app = router(api, Path::new("absent")).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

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
    let url = start(None).await;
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

/// Le salon s'éteint par une scène quand la dernière personne part.
#[tokio::test]
async fn the_last_departure_runs_a_scene() {
    let accounts = Arc::new(Accounts::new(Arc::new(Store::open(":memory:".as_ref()).unwrap())).unwrap());
    let code = accounts.setup_code().await.unwrap().unwrap().to_owned();
    let url = start(Some(accounts)).await;
    let alice = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, admin) = http(&url, "POST", "setup", "", &alice).await;
    let bob = json!({"name": "Bob", "password": "autre secret", "role": "member"});
    assert_eq!(http(&url, "POST", "accounts", &admin, &bob).await.0, 201);
    let (_, member) = http(&url, "POST", "session", "", &bob).await;
    let mut socket = open(&url, &admin).await.unwrap();

    let lamp = "salon.plafonnier";
    let scene = |device: &str| json!({"name": "Départ", "commands": [{"device": device, "command": "set_power", "value": false}]});
    assert_eq!(http(&url, "POST", "scenes", &admin, &scene(lamp)).await.0, 201);
    assert_eq!(http(&url, "POST", "scenes", &admin, &scene("absent")).await.0, 201);
    assert_eq!(http(&url, "POST", "scenes/2/run", &member, &json!(null)).await.0, 409);
    let automation = json!({
        "name": "Tout éteindre",
        "triggers": [{"on": "presence", "home": false}],
        "actions": [{"do": "scene", "scene": 1}]
    });
    assert_eq!(http(&url, "POST", "automations", &admin, &automation).await.0, 201);
    assert_eq!(http(&url, "DELETE", "scenes/1", &admin, &json!(null)).await.0, 409);

    send(&mut socket, lamp, "set_power", json!(false)).await;
    send(&mut socket, lamp, "set_power", json!(true)).await;
    power(&mut socket, lamp, true).await;
    assert_eq!(http(&url, "PUT", "presence", &admin, &json!({"home": false})).await.0, 204);
    // Bob est encore là : la lampe reste allumée jusqu'à son départ.
    let still_on = timeout(Duration::from_secs(1), power(&mut socket, lamp, false)).await;
    assert!(still_on.is_err());
    assert_eq!(http(&url, "PUT", "presence", &member, &json!({"home": false})).await.0, 204);
    power(&mut socket, lamp, false).await;
}
