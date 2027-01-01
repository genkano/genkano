//! Une automatisation créée par l'API pilote la maison simulée.
#![allow(clippy::unwrap_used)]

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::SinkExt;
use genkano_server::{Accounts, Api, Site, Store, router, simulate};
use serde_json::{Value, json};
use support::{Folder, Socket, http, open, post, read, shipped, start_server_with, wait_for};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

async fn start(accounts: Option<Arc<Accounts>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let api = Api {
        hub: simulate(Site { shipped: shipped(), ..Site::default() }).unwrap(),
        accounts,
        backups: None,
        updates: Arc::default(),
        logs: Default::default(),
        encrypted: false,
        remote: None,
    };
    let app = router(api, Path::new("absent")).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Attend que l'extension soit prête, sans compte : elle ne rejoue pas ce qui l'a précédée.
async fn engine_ready(url: &str, socket: &mut Socket) {
    wait_for(socket, |message| message["automated"] == true).await;
    let trial = json!({"automation": {"name": "Essai", "triggers": [{"on": "presence", "home": true}], "actions": [{"do": "wait", "seconds": 1}]}, "trigger": 0});
    assert_eq!(http(url, "POST", "automations/trial", "", &trial).await.0, 200);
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
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_lamp_follows_another_then_goes_out() {
    let url = start(None).await;
    let mut socket = open(&url, "").await.unwrap();
    engine_ready(&url, &mut socket).await;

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
#[ignore = "demande la cible wasm32-wasip2"]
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
    wait_for(&mut socket, |message| message["automated"] == true).await;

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

/// Une automatisation gardée par une version plus ancienne, puis tout ce que
/// l'extension répond, et ce qui reste quand elle est arrêtée.
#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn the_engine_answers_until_it_is_stopped() {
    let folder = Folder::new("moteur");
    let shipped = shipped();
    let (_server, url, _) = start_server_with(&["--extensions", shipped.to_str().unwrap()], &folder, false);
    let mut socket = open(&url, "").await.unwrap();
    wait_for(&mut socket, |message| message["automated"] == true).await;
    let place = json!({"latitude": 45.5, "longitude": -73.6, "time_zone": "America/Toronto"});
    assert_eq!(http(&url, "PUT", "place", "", &place).await.0, 204);
    let automation = json!({
        "name": "Le soir",
        "triggers": [{"on": "sun", "event": "sunset"}],
        "conditions": [{"if": "sun", "up": true}],
        "actions": [
            {"do": "command", "device": "salon.plafonnier", "command": "set_power", "value": true},
            {"do": "command", "device": "salon.plafonnier", "command": "set_lock", "value": false}
        ]
    });
    assert_eq!(http(&url, "POST", "automations", "", &automation).await.0, 201);
    assert_eq!(read(&url, "automations/1/traces", "").await, json!([]));
    assert_eq!(http(&url, "GET", "automations/2/traces", "", &json!(null)).await.0, 404);

    let trial = |trigger| json!({"automation": automation, "trigger": trigger, "forced": true});
    let played = post(&url, "automations/trial", &trial(0)).await;
    assert_eq!(played["outcome"], "finished");
    assert_eq!(played["steps"][0]["problems"], json!(null));
    assert_eq!(played["steps"][1]["problems"][0]["device"], "salon.plafonnier");
    assert_eq!(http(&url, "POST", "automations/trial", "", &trial(1)).await.0, 422);

    let listed = read(&url, "extensions", "").await;
    let engine = listed.as_array().unwrap().iter().find(|one| one["id"] == "automation").unwrap();
    let choice = |enabled| json!({"permissions": engine["permissions"], "devices": "all", "enabled": enabled});
    assert_eq!(http(&url, "PUT", "extensions/automation", "", &choice(false)).await.0, 200);
    wait_for(&mut socket, |message| message["automated"] == false).await;
    assert_eq!(http(&url, "GET", "automations/1/traces", "", &json!(null)).await.0, 409);
    assert_eq!(http(&url, "POST", "automations/trial", "", &trial(0)).await.0, 409);
    // Les règles restent dans la maison, et se changent encore.
    assert_eq!(http(&url, "PUT", "automations/1", "", &automation).await.0, 204);
    assert_eq!(read(&url, "automations", "").await[0]["name"], "Le soir");
    assert_eq!(http(&url, "PUT", "extensions/automation", "", &choice(true)).await.0, 200);
    wait_for(&mut socket, |message| message["automated"] == true).await;
    assert_eq!(read(&url, "automations/1/traces", "").await, json!([]));
}
