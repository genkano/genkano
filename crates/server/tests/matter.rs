//! Le programme réel, un vrai serveur Matter et des appareils Matter virtuels.
//!
//! Cet essai est ignoré par défaut. Il demande Node.js, puis une seule fois
//! `npm ci --prefix crates/matter/tests/maison`.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::time::Duration;

use futures_util::SinkExt;
use serde_json::{Value, json};
use support::{Folder, Running, Socket, free_port, http, open, start_server_with, wait_for};
use tokio::time::sleep;
use tokio_tungstenite::tungstenite::Message;

/// Un programme Node.js qui n'utilise que l'IPv4 de cette machine.
fn node(script: &str) -> Command {
    let folder = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../matter/tests/maison"));
    assert!(folder.join("node_modules").is_dir(), "lancer d'abord : npm ci --prefix crates/matter/tests/maison");
    let mut command = Command::new("node");
    command.current_dir(folder).args(["--import", "./ipv4.mjs", script]);
    command
}

/// Lance la lampe et le pont. Rend de quoi agir dessus et leurs codes.
fn start_devices(folder: &Folder) -> (Running, ChildStdin, Vec<String>) {
    let mut command = node("appareils.mjs");
    command.arg(folder.0.join("appareils")).arg(free_port().to_string());
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
    let mut codes = Vec::new();
    for line in lines.by_ref().take_while(|line| line != "prêts") {
        codes.extend(line.strip_prefix("code ").map(str::to_owned));
    }
    // Lire la suite : un journal plein bloquerait les appareils.
    std::thread::spawn(move || lines.for_each(drop));
    (Running(child), input, codes)
}

fn start_matter(port: u16, folder: &Folder) -> Running {
    let mut command = node("node_modules/matter-server/dist/esm/MatterServer.js");
    command.args(["--port", &port.to_string(), "--listen-address", "127.0.0.1", "--storage-path"]);
    command.arg(folder.0.join("matter"));
    // Rien ne sort de cette machine, et les appareils virtuels ont des certificats d'essai.
    command.args(["--enable-test-net-dcl", "--dcl-offline", "--disable-ota", "--disable-dashboard"]);
    Running(command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap())
}

/// Envoie une commande et attend que l'appareil la confirme.
async fn run(screen: &mut Socket, device: &str, command: &str, value: Value) {
    let request = json!({"device": device, "command": command, "value": value});
    screen.send(Message::text(request.to_string())).await.unwrap();
    let end = wait_for(screen, |message| {
        let status = &message["event"]["data"]["status"]["status"];
        message["event"]["device"] == device && (status == "confirmed" || status == "failed")
    })
    .await;
    assert_eq!(end["event"]["data"]["status"]["status"], "confirmed", "{command} : {end}");
}

fn names(message: &Value) -> Vec<&str> {
    let devices = message["home"]["devices"].as_array();
    devices.into_iter().flatten().filter_map(|device| device["name"].as_str()).collect()
}

#[tokio::test]
#[ignore = "demande Node.js et le serveur Matter"]
async fn matter_devices_are_added_controlled_and_removed() {
    let folder = Folder::new("matter");
    let port = free_port();
    let (_devices, mut input, codes) = start_devices(&folder);
    let matter = start_matter(port, &folder);
    let address = format!("127.0.0.1:{port}");
    let (_server, url, code) = start_server_with(&["--matter", &address], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    wait_for(&mut screen, |message| message["offline"] == json!([])).await;

    // Un chiffre faux ne correspond plus à la somme de contrôle du code.
    let wrong = json!({"code": "34970112331"});
    assert_eq!(http(&url, "POST", "matter", &cookie, &wrong).await.0, 422);
    for code in codes {
        assert_eq!(http(&url, "POST", "matter", &cookie, &json!({"code": code})).await.0, 204);
    }
    let mut screen = open(&url, &cookie).await.unwrap();
    let home = wait_for(&mut screen, |message| names(message).len() == 6).await;
    let id = |name: &str| {
        let devices = home["home"]["devices"].as_array().unwrap();
        devices.iter().find(|device| device["name"] == name).unwrap()["id"].as_str().unwrap().to_owned()
    };

    let nodes = home["matter"]["nodes"].as_array().unwrap();
    let node = nodes.iter().find(|node| node["name"] == "Lampe").unwrap()["address"].as_str().unwrap();
    let node = format!("matter/{node}");

    let lamp = id("Lampe");
    run(&mut screen, &lamp, "set_brightness", json!(40)).await;
    run(&mut screen, &lamp, "set_color_temperature", json!(400)).await;
    run(&mut screen, &lamp, "set_power", json!(false)).await;
    run(&mut screen, &lamp, "set_power", json!(false)).await;
    run(&mut screen, &id("Volet"), "set_cover_position", json!(20)).await;
    run(&mut screen, &id("Serrure"), "set_lock", json!(false)).await;
    run(&mut screen, &id("Radiateur"), "set_target_temperature", json!(215)).await;
    run(&mut screen, &id("Radiateur"), "set_heating_mode", json!("off")).await;

    writeln!(input, "temperature 2222\nappui 2").unwrap();
    let warm = json!({"capability": "temperature", "value": 222});
    wait_for(&mut screen, |message| message["event"]["data"] == warm).await;
    let press = wait_for(&mut screen, |message| message["event"]["event"] == "action_triggered").await;
    assert_eq!((&press["event"]["device"], &press["event"]["data"]), (&json!(id("Télécommande")), &json!("2_single")));

    assert_eq!(http(&url, "PUT", &node, &cookie, &json!({"name": "Lustre"})).await.0, 204);
    wait_for(&mut screen, |message| names(message).contains(&"Lustre")).await;

    // Le serveur Matter s'arrête, puis revient avec les mêmes appareils.
    drop(matter);
    wait_for(&mut screen, |message| message["offline"] == json!(["matter"])).await;
    sleep(Duration::from_millis(500)).await;
    let _matter = start_matter(port, &folder);
    let back = |message: &Value| {
        let event = &message["event"];
        event["device"] == lamp && event["event"] == "availability_changed" && event["data"] == true
    };
    wait_for(&mut screen, back).await;
    run(&mut screen, &lamp, "set_power", json!(true)).await;

    assert_eq!(http(&url, "DELETE", &node, &cookie, &json!(null)).await.0, 204);
    wait_for(&mut screen, |message| message["type"] == "snapshot" && names(message).len() == 5).await;
    assert_eq!(http(&url, "DELETE", &node, &cookie, &json!(null)).await.0, 404);
}
