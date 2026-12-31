//! Le programme réel et un écran ESPHome : l'ajout, les commandes, et ce que
//! l'écran commande lui-même dans la maison.
#![allow(clippy::unwrap_used)]

mod support;

use std::process::{Command, Stdio};
use std::time::Duration;

use futures_util::SinkExt;
use rusty_home_esphome::wire::{Writer, put_varint, varint};
use serde_json::{Value, json};
use support::{Folder, Running, Socket, http, open, shipped, start_server_with, wait_for};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

/// Un écran simulé : une lampe de couleur et une prise. Il dit ce qu'il reçoit
/// de la maison, et envoie ce qu'on lui donne.
struct Screen {
    port: u16,
    heard: mpsc::UnboundedReceiver<(u32, Vec<u8>)>,
    say: mpsc::UnboundedSender<(u32, Vec<u8>)>,
}

const MAC: &str = "7c:9e:bd:00:11:22";

impl Screen {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (hear, heard) = mpsc::unbounded_channel();
        let (say, mut said) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                serve(stream, &hear, &mut said).await;
            }
        });
        Self { port, heard, say }
    }

    /// Le prochain message de ce numéro.
    async fn next(&mut self, wanted: u32) -> Vec<u8> {
        let search = async {
            loop {
                let (kind, payload) = self.heard.recv().await.unwrap();
                if kind == wanted {
                    return payload;
                }
            }
        };
        timeout(Duration::from_secs(10), search).await.unwrap()
    }

    /// Appuie sur un bouton de l'écran.
    fn call(&self, service: &str, data: &[(&str, &str)]) {
        let mut message = Writer::default().text(1, service).done();
        for (key, value) in data {
            let pair = Writer::default().text(1, key).text(2, value).done();
            message.push(2 << 3 | 2);
            put_varint(&mut message, pair.len() as u64);
            message.extend(pair);
        }
        self.say.send((35, message)).unwrap();
    }
}

async fn send(stream: &mut TcpStream, (kind, payload): (u32, Vec<u8>)) -> bool {
    let mut frame = vec![0];
    put_varint(&mut frame, payload.len() as u64);
    put_varint(&mut frame, kind.into());
    frame.extend(payload);
    stream.write_all(&frame).await.is_ok()
}

async fn serve(
    mut stream: TcpStream,
    hear: &mpsc::UnboundedSender<(u32, Vec<u8>)>,
    said: &mut mpsc::UnboundedReceiver<(u32, Vec<u8>)>,
) {
    let mut received = Vec::new();
    loop {
        while let Some((length, (kind, rest))) =
            received.get(1..).and_then(varint).and_then(|(length, rest)| Some((length as usize, varint(rest)?)))
            && let Some(payload) = rest.get(..length)
        {
            let (kind, payload) = (kind as u32, payload.to_vec());
            let used = received.len() - rest.len() + length;
            received.drain(..used);
            let named = |key: u32, name: &str| Writer::default().fixed(2, key).text(3, name);
            let answers = match kind {
                1 => vec![(2, Writer::default().number(1, 1_u32).done())],
                9 => vec![(10, Writer::default().text(2, "ecran").text(3, MAC).text(13, "Écran").done())],
                11 => vec![
                    (15, named(1, "Bandeau").number(12, 35_u32).done()),
                    (17, named(2, "Prise").done()),
                    (19, Vec::new()),
                ],
                20 => vec![(26, Writer::default().fixed(1, 2).done())],
                38 => vec![
                    (39, Writer::default().text(1, "light.salon").done()),
                    (39, Writer::default().text(1, "light.salon").text(2, "rgb_color").done()),
                ],
                // La prise annonce son nouvel état.
                33 => vec![(26, payload.clone())],
                7 => vec![(8, Vec::new())],
                _ => Vec::new(),
            };
            hear.send((kind, payload)).unwrap();
            for answer in answers {
                if !send(&mut stream, answer).await {
                    return;
                }
            }
        }
        tokio::select! {
            read = stream.read_buf(&mut received) => if !matches!(read, Ok(1..)) { return },
            Some(message) = said.recv() => if !send(&mut stream, message).await { return },
        }
    }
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

fn device(message: &Value, name: &str) -> Option<String> {
    let devices = message["home"]["devices"].as_array()?;
    Some(devices.iter().find(|device| device["name"] == name)?["id"].as_str()?.to_owned())
}

/// Lance une maison qui ne relie que des appareils ESPHome.
async fn house(folder: &Folder) -> (Running, String, String) {
    let shipped = shipped();
    let (server, url, code) =
        start_server_with(&["--esphome", "--extensions", shipped.to_str().unwrap()], folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    (server, url, cookie)
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_screen_is_added_and_drives_the_house() {
    let folder = Folder::new("esphome");
    let mut device_screen = Screen::start().await;
    let (server, url, cookie) = house(&folder).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    let empty = wait_for(&mut screen, |message| message["type"] == "snapshot").await;
    assert_eq!((&empty["esphome"], &empty["offline"]), (&json!({"nodes": []}), &json!([])));

    let board = json!({"host": "127.0.0.1", "port": device_screen.port});
    let key = "cnVzdHktaG9tZS1lc3NhaS1lY3Jhbi1jbGUtMzJvY3Q=";
    let keyed = json!({"host": "127.0.0.1", "port": device_screen.port, "key": key});
    assert_eq!(http(&url, "POST", "esphome", "", &board).await.0, 401);
    assert_eq!(http(&url, "POST", "esphome", &cookie, &json!({"host": "http://a"})).await.0, 422);
    assert_eq!(http(&url, "POST", "esphome", &cookie, &json!({"host": "127.0.0.1", "port": 1})).await.0, 502);
    assert_eq!(http(&url, "POST", "esphome", &cookie, &keyed).await.0, 502);
    assert_eq!(http(&url, "POST", "esphome", &cookie, &board).await.0, 201);

    let ready = |message: &Value| device(message, "Écran Bandeau").is_some();
    let home = wait_for(&mut screen, ready).await;
    let (lamp, plug) = (device(&home, "Écran Bandeau").unwrap(), device(&home, "Écran Prise").unwrap());
    run(&mut screen, &plug, "set_power", json!(true)).await;
    run(&mut screen, &plug, "set_power", json!(true)).await;

    // L'écran nomme sa lampe. Rien ne se passe avant qu'une personne la choisisse.
    let named = |message: &Value| message["esphome"]["nodes"][0]["calls"][0]["name"] == "light.salon";
    wait_for(&mut open(&url, &cookie).await.unwrap(), named).await;
    let links = format!("esphome/{MAC}/links");
    let link = |device: &str| json!({"name": "light.salon", "device": device});
    assert_eq!(http(&url, "PUT", &links, &cookie, &link("absent")).await.0, 422);
    assert_eq!(http(&url, "PUT", "esphome/02:00:00:00:00:09/links", &cookie, &link(&plug)).await.0, 404);
    assert_eq!(http(&url, "PUT", &links, &cookie, &link(&plug)).await.0, 204);
    let state = device_screen.next(40).await;
    assert_eq!(state, Writer::default().text(1, "light.salon").text(2, "on").done());
    device_screen.call("light.toggle", &[("entity_id", "light.salon")]);
    let state = device_screen.next(40).await;
    assert_eq!(state, Writer::default().text(1, "light.salon").text(2, "off").done());

    // Une couleur choisie sur l'écran atteint la lampe.
    assert_eq!(http(&url, "PUT", &links, &cookie, &link(&lamp)).await.0, 204);
    device_screen.call("light.turn_on", &[("entity_id", "light.salon"), ("rgb_color", "[0, 0, 255]")]);
    let mut colored = device_screen.next(32).await;
    if rusty_home_esphome::wire::fields(&colored).unwrap().iter().all(|(field, _)| *field != 9) {
        colored = device_screen.next(32).await;
    }
    let blue = rusty_home_esphome::wire::fields(&colored).unwrap().into_iter().find(|(field, _)| *field == 9).unwrap();
    assert_eq!(blue.1.float(), 1.0);

    // Après une coupure, la maison retrouve l'écran, ses appareils et ses choix.
    drop(server);
    let shipped = shipped();
    let (_server, url, _) =
        start_server_with(&["--esphome", "--extensions", shipped.to_str().unwrap()], &folder, false);
    let mut screen = open(&url, &cookie).await.unwrap();
    let home = wait_for(&mut screen, ready).await;
    assert_eq!(device(&home, "Écran Bandeau"), Some(lamp.clone()));
    let kept = |message: &Value| message["esphome"]["nodes"][0]["calls"][0]["device"] == lamp.as_str();
    wait_for(&mut open(&url, &cookie).await.unwrap(), kept).await;

    let own = format!("esphome/{MAC}");
    assert_eq!(http(&url, "DELETE", &own, &cookie, &Value::Null).await.0, 204);
    wait_for(&mut screen, |message| message["home"]["devices"] == json!([])).await;
    assert_eq!(http(&url, "DELETE", &own, &cookie, &Value::Null).await.0, 404);
}

/// Le vrai programme d'ESPHome, avec son chiffrement. L'écran virtuel appelle
/// Rusty Home toutes les trois secondes.
#[tokio::test]
#[ignore = "demande ESPHome : compiler crates/esphome/tests/ecran.yaml et donner le programme dans ESPHOME_SCREEN"]
async fn a_real_firmware_is_understood() {
    // Les autres essais marqués `ignored` tournent sans ce programme.
    let Ok(program) = std::env::var("ESPHOME_SCREEN") else {
        eprintln!("ESPHOME_SCREEN manque : vrai programme ESPHome non essayé");
        return;
    };
    let log = std::fs::File::create(std::env::temp_dir().join("ecran-esphome.log")).unwrap();
    let _firmware = Running(Command::new(program).stdout(log).stderr(Stdio::null()).spawn().unwrap());
    let folder = Folder::new("esphome-real");
    let (_server, url, cookie) = house(&folder).await;
    let board = |key: &str| json!({"host": "127.0.0.1", "port": 16053, "key": key});
    let wrong = "YXV0cmUtY2xlLWQtZXNzYWktZGUtMzItb2N0ZXRzISE=";
    assert_eq!(http(&url, "POST", "esphome", &cookie, &board("")).await.0, 502);
    assert_eq!(http(&url, "POST", "esphome", &cookie, &board(wrong)).await.0, 502);
    let added = http(&url, "POST", "esphome", &cookie, &board("cnVzdHktaG9tZS1lc3NhaS1lY3Jhbi1jbGUtMzJvY3Q=")).await;
    assert_eq!(added.0, 201);

    let mut screen = open(&url, &cookie).await.unwrap();
    let home = wait_for(&mut screen, |message| device(message, "Écran salon Bandeau").is_some()).await;
    let id = |name: &str| device(&home, &format!("Écran salon {name}")).unwrap();
    assert!(device(&home, "Écran salon Redémarrer").is_none());
    let (lamp, plug, white) = (id("Bandeau"), id("Prise"), id("Plafonnier"));
    run(&mut screen, &lamp, "set_color", json!({"hue": 240, "saturation": 100})).await;
    for on in [true, true, false, false] {
        run(&mut screen, &lamp, "set_power", json!(on)).await;
        run(&mut screen, &plug, "set_power", json!(on)).await;
    }
    run(&mut screen, &lamp, "set_brightness", json!(40)).await;
    run(&mut screen, &lamp, "set_color", json!({"hue": 200, "saturation": 60})).await;
    run(&mut screen, &white, "set_color_temperature", json!(300)).await;
    run(&mut screen, &white, "set_brightness", json!(70)).await;
    run(&mut screen, &white, "set_color_temperature", json!(500)).await;
    run(&mut screen, &id("Volet"), "set_cover_position", json!(35)).await;
    run(&mut screen, &id("Radiateur"), "set_target_temperature", json!(215)).await;
    run(&mut screen, &id("Radiateur"), "set_heating_mode", json!("off")).await;

    let links = "esphome/02:00:00:00:00:01/links";
    let known = |message: &Value| message["esphome"]["nodes"][0]["calls"].as_array().is_some_and(|all| all.len() == 2);
    wait_for(&mut open(&url, &cookie).await.unwrap(), known).await;
    for (name, device) in [("light.salon", &lamp), ("switch.bureau", &plug)] {
        assert_eq!(http(&url, "PUT", links, &cookie, &json!({"name": name, "device": device})).await.0, 204);
    }
    // Orange, comme l'écran le demande.
    let orange = json!({"capability": "color", "value": {"hue": 30, "saturation": 100}});
    let seen = |device: &str, value: &Value| {
        let (device, value) = (device.to_owned(), value.clone());
        move |message: &Value| message["event"]["device"] == device.as_str() && message["event"]["data"] == value
    };
    wait_for(&mut screen, seen(&lamp, &orange)).await;
    for on in [true, false, true] {
        wait_for(&mut screen, seen(&plug, &json!({"capability": "power", "value": on}))).await;
    }
}
