//! Le programme réel et une extension qui décrit elle-même les réglages de son appareil.
#![allow(clippy::unwrap_used)]

mod support;

use futures_util::SinkExt;
use serde_json::{Value, json};
use support::{Folder, Socket, built, http, install, open, read, start_server_with, wait_for};
use tokio_tungstenite::tungstenite::Message;

/// Demande un changement et rend son dernier état.
async fn adjust(socket: &mut Socket, control: &str, value: Value) -> Value {
    let asked = json!({"device": "robot:1", "control": control, "value": value});
    socket.send(Message::text(asked.to_string())).await.unwrap();
    let ended = |message: &Value| {
        let status = &message["event"]["data"]["status"]["status"];
        status == "confirmed" || status == "failed" || message["type"] == "rejected"
    };
    wait_for(socket, ended).await
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn an_extension_brings_settings_genkano_does_not_know() {
    let folder = Folder::new("reglages");
    let (_server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &built("crates/extension/tests/robot", "robot")).await;

    let mut socket = open(&url, &cookie).await.unwrap();
    wait_for(&mut socket, |message| message["controls"]["robot:1"].as_array().is_some_and(|all| all.len() == 7)).await;
    // La dernière valeur annoncée au départ.
    let known = |message: &Value| message["controls"]["robot:1"][4]["value"] == "Presque plein";
    let mut socket = loop {
        let mut socket = open(&url, &cookie).await.unwrap();
        if known(&wait_for(&mut socket, |message| message["type"] == "snapshot").await) {
            break socket;
        }
    };

    // Elle dessine un plan, et y pose le robot.
    let drawn = |home: &Value| home["maps"]["robot:1"].clone();
    let snapshot = wait_for(&mut open(&url, &cookie).await.unwrap(), |message| message["type"] == "snapshot").await;
    assert_eq!(drawn(&snapshot)["zones"][0]["outline"], json!([[[0, 0], [200, 0], [200, 300], [0, 300]]]));
    assert_eq!(drawn(&snapshot)["marks"], json!([{"sign": "device", "at": [100, 150], "heading": 90}]));

    // Elle apporte aussi ses textes dans d'autres langues.
    let snapshot = wait_for(&mut open(&url, &cookie).await.unwrap(), |message| message["type"] == "snapshot").await;
    assert!(snapshot["phrases"].as_u64().unwrap() > 0);
    let english = read(&url, "phrases/en", &cookie).await;
    assert_eq!(english["Aspiration"], "Suction");

    let asked = json!({"device": "robot:1", "control": "suction", "value": "max"});
    socket.send(Message::text(asked.to_string())).await.unwrap();
    let moved = wait_for(&mut socket, |message| message["type"] == "marks").await;
    assert_eq!((&moved["device"], &moved["marks"][0]["at"]), (&json!("robot:1"), &json!([300, 150])));
    let told = wait_for(&mut socket, |message| message["type"] == "reading").await;
    assert_eq!(told, json!({"type": "reading", "device": "robot:1", "control": "suction", "value": "max"}));
    let status = |answer: &Value| answer["event"]["data"]["status"].clone();
    let confirmed = json!({"status": "confirmed"});
    wait_for(&mut socket, |message| status(message) == confirmed).await;

    for (control, value) in [("program", json!("kitchen")), ("water", json!(20)), ("empty", Value::Null)] {
        assert_eq!(status(&adjust(&mut socket, control, value).await), confirmed, "{control}");
    }
    let failed = json!({"status": "failed", "reason": "le robot est coincé"});
    assert_eq!(status(&adjust(&mut socket, "reset", Value::Null).await), failed);
    for (control, value) in [("water", json!(22)), ("suction", json!("turbo")), ("dust", json!("vide"))] {
        let refused = adjust(&mut socket, control, value).await;
        assert_eq!(refused["reason"], "ce réglage n'accepte pas cette valeur", "{control}");
    }
    assert_eq!(adjust(&mut socket, "absent", json!(true)).await["reason"], "cet appareil n'a pas ce réglage");
}
