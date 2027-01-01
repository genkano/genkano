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

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{
    Folder, Running, Socket, free_port, http, open, read, shipped, start_server_with, wait_for, wait_longer_for,
};
use tokio::net::TcpListener;
use tokio::time::{Instant, sleep};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

/// Un programme Node.js qui n'utilise que l'IPv4 de cette machine.
fn node(script: &str) -> Command {
    let folder = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../matter/tests/maison"));
    assert!(folder.join("node_modules").is_dir(), "lancer d'abord : npm ci --prefix crates/matter/tests/maison");
    let mut command = Command::new("node");
    command.current_dir(folder).args(["--import", "./ipv4.mjs", script]);
    command
}

/// Lance la lampe, le pont et l'aspirateur. Rend de quoi agir dessus et leurs codes.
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
    let shipped = shipped();
    let (_server, url, code) =
        start_server_with(&["--matter", &address, "--extensions", shipped.to_str().unwrap()], &folder, true);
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
    let home = wait_for(&mut screen, |message| names(message).len() == 7).await;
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

    let vacuum = id("Aspirateur");
    run(&mut screen, &vacuum, "set_vacuum", json!("clean")).await;
    run(&mut screen, &vacuum, "set_vacuum", json!("pause")).await;
    run(&mut screen, &vacuum, "set_vacuum", json!("clean")).await;
    run(&mut screen, &vacuum, "set_vacuum", json!("dock")).await;
    writeln!(input, "aspirateur 66").unwrap();
    let docked = json!({"capability": "vacuum", "value": "docked"});
    wait_for(&mut screen, |message| message["event"]["data"] == docked).await;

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
    wait_for(&mut screen, |message| message["type"] == "snapshot" && names(message).len() == 6).await;
    assert_eq!(http(&url, "DELETE", &node, &cookie, &json!(null)).await.0, 404);
}

/// La lampe et le pont du vrai serveur, répétés. Le vrai serveur envoie aussi des
/// réglages que Genkano n'utilise pas : ils sont imités par du texte.
fn large_home(copies: u64) -> Vec<Value> {
    let nodes: Vec<Value> = serde_json::from_str(include_str!("../../matter/tests/nodes.json")).unwrap();
    let copy = |copy: u64| {
        nodes.iter().take(2).cloned().zip(0..).map(move |(mut node, at)| {
            node["node_id"] = json!(copy * 2 + at + 1);
            for attribute in 0..400 {
                node["attributes"][format!("0/53/{attribute}")] = json!("x".repeat(32));
            }
            node
        })
    };
    (0..copies).flat_map(copy).collect()
}

/// Un serveur Matter réduit à ses messages, dont tous les appareils acceptent
/// d'être éteints ou allumés.
async fn fake_matter(listener: TcpListener, nodes: Vec<Value>) {
    let hello = json!({
        "fabric_id": 1, "compressed_fabric_id": 7, "fabric_index": 1, "schema_version": 15,
        "min_supported_schema_version": 11, "sdk_version": "essai", "bluetooth_enabled": false,
    });
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    socket.send(Message::text(hello.to_string())).await.unwrap();
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(text) = message else { continue };
        let request: Value = serde_json::from_str(&text).unwrap();
        let listening = request["command"] == "start_listening";
        let result = if listening { json!(nodes) } else { Value::Null };
        let reply = json!({"message_id": request["message_id"], "result": result});
        socket.send(Message::text(reply.to_string())).await.unwrap();
        if request["command"] == "device_command" {
            let args = &request["args"];
            let value = json!([args["node_id"], "1/6/0", args["command_name"] == "On"]);
            let change = json!({"event": "attribute_updated", "data": value});
            socket.send(Message::text(change.to_string())).await.unwrap();
        }
    }
}

/// Ouvre un nouvel écran quand la maison connaît l'état de ce nombre d'appareils.
async fn settled(url: &str, cookie: &str, expected: usize) -> Socket {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let mut screen = open(url, cookie).await.unwrap();
        let home = wait_for(&mut screen, |message| message["type"] == "snapshot").await;
        let known = home["states"].as_object().map_or(0, |states| states.len());
        if known == expected {
            return screen;
        }
        assert!(Instant::now() < end, "{known} appareils ont un état");
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_large_matter_home_fits_in_the_extension() {
    let folder = Folder::new("grande-matter");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    // Environ 200 appareils physiques et 4 Mo en un seul message.
    let nodes = large_home(100);
    let size = json!(nodes).to_string().len();
    assert!(size > 3_500_000, "{size}");
    tokio::spawn(fake_matter(listener, nodes));
    let shipped = shipped();
    let options = ["--matter", &address, "--extensions", shipped.to_str().unwrap()];
    let (server, url, code) = start_server_with(&options, &folder, true);
    let started = Instant::now();
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    // Une lampe, et les cinq appareils du pont, cent fois.
    // Quatre secondes sur une machine libre, mais seize déjà sur une machine chargée.
    let home = wait_longer_for(&mut screen, Duration::from_secs(60), |message| names(message).len() == 600).await;
    println!("600 appareils en {:?}, {:.1} Mo", started.elapsed(), server.memory_mb());
    let devices = home["home"]["devices"].as_array().unwrap();
    let lamp = devices.iter().rfind(|device| device["name"] == "Lampe").unwrap()["id"].as_str().unwrap();
    // Leurs états suivent d'un coup : un écran en retard reçoit alors la maison entière
    // à la place des messages perdus, parfois sans la confirmation d'une commande.
    // Les cent télécommandes n'ont pas d'état.
    let mut screen = settled(&url, &cookie, 500).await;
    run(&mut screen, lamp, "set_power", json!(true)).await;

    // Arrêtée, l'extension emmène ses appareils et son réseau.
    let listed = read(&url, "extensions", &cookie).await;
    let bridge = listed.as_array().unwrap().iter().find(|one| one["id"] == "matter").unwrap();
    assert_eq!(bridge["shipped"], true);
    let choice = json!({"permissions": bridge["permissions"], "devices": "all", "enabled": false});
    assert!(http(&url, "PUT", "extensions/matter", &cookie, &choice).await.0 < 300);
    let gone = |message: &Value| message["home"]["devices"] == json!([]) && message["matter"].is_null();
    assert_eq!(wait_for(&mut screen, gone).await["offline"], json!([]));
    assert_eq!(http(&url, "DELETE", "matter/1", &cookie, &json!(null)).await.0, 404);
    assert_eq!(http(&url, "DELETE", "extensions/matter", &cookie, &json!(null)).await.0, 409);
}
