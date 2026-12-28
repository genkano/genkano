//! Le programme réel, plus de 500 entités et un courtier Mosquitto.
//!
//! `cargo test --release -p rusty-home-server --test performance -- --ignored --nocapture`
//! affiche les mesures. Le plan demande sur un Raspberry Pi 4 moins de 100 Mo,
//! 2 s de démarrage et 20 ms par commande. Les limites d'ici sont plus basses :
//! une machine de développement va plusieurs fois plus vite.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rumqttc::{AsyncClient, Event, MqttOptions, NetworkOptions, Packet, QoS};
use serde_json::{Value, json};
use support::{http, open, wait_for};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

/// Exemplaires de chaque appareil du fichier d'essai.
const COPIES: usize = 30;
const COMMANDS: usize = 300;
/// Écrans ouverts en même temps.
const SCREENS: usize = 5;

const MEMORY_MAX_MB: f64 = 30.0;
const START_MAX: Duration = Duration::from_millis(500);
const LATENCY_MAX: Duration = Duration::from_millis(5);

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    fn memory_mb(&self) -> f64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.0.id())).unwrap();
        let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:")).unwrap();
        line.trim().trim_end_matches(" kB").parse::<f64>().unwrap() / 1024.0
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Lance le programme. Rend l'adresse en direct et le code du premier compte.
fn start_server(broker: u16, folder: &Folder, first: bool) -> (Running, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rusty-home"));
    command.args(["--adresse", "127.0.0.1:0", "--zigbee2mqtt", &format!("127.0.0.1:{broker}")]);
    command.arg("--donnees").arg(folder.0.join("maison.db")).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
    let mut after = |text: &str| {
        let line = lines.find(|line| line.contains(text)).unwrap();
        line.split_once(text).unwrap().1.to_owned()
    };
    let url = format!("ws://{}/api/v1/live", after("http://"));
    let code = if first { after("l'interface : ") } else { String::new() };
    (Running(child), url, code)
}

/// Les appareils du fichier d'essai, en plusieurs exemplaires.
fn devices() -> Value {
    let known: Vec<Value> = serde_json::from_str(include_str!("../../zigbee/tests/devices.json")).unwrap();
    let copies = (0..COPIES).flat_map(|copy| {
        known.iter().enumerate().map(move |(index, device)| {
            let mut device = device.clone();
            device["ieee_address"] = json!(format!("0x{copy:08x}{index:08x}"));
            device["friendly_name"] = json!(format!("{} {copy}", device["friendly_name"].as_str().unwrap()));
            device
        })
    });
    copies.collect()
}

/// Joue Zigbee2MQTT : confirme chaque commande et la signale avec son heure d'arrivée.
fn fake_zigbee2mqtt(port: u16) -> (AsyncClient, UnboundedReceiver<Instant>) {
    let mut options = MqttOptions::new("zigbee2mqtt", "127.0.0.1", port);
    options.set_max_packet_size(1 << 24, 1 << 24);
    let (client, mut events) = AsyncClient::new(options, 64);
    let mut network = NetworkOptions::new();
    network.set_tcp_nodelay(true);
    events.set_network_options(network);
    let (arrived, arrivals) = unbounded_channel();
    let answers = client.clone();
    tokio::spawn(async move {
        loop {
            match events.poll().await {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    answers.subscribe("zigbee2mqtt/+/set", QoS::AtLeastOnce).await.unwrap();
                    for (topic, payload) in [("devices", devices()), ("state", json!({"state": "online"}))] {
                        let topic = format!("zigbee2mqtt/bridge/{topic}");
                        answers.publish(topic, QoS::AtLeastOnce, true, payload.to_string()).await.unwrap();
                    }
                }
                Ok(Event::Incoming(Packet::Publish(message))) => arrived.send((Instant::now(), message)).unwrap(),
                Ok(_) => {}
                Err(_) => sleep(Duration::from_millis(50)).await,
            }
        }
    });
    let (commands, received) = unbounded_channel();
    let mut arrivals: UnboundedReceiver<(Instant, rumqttc::Publish)> = arrivals;
    let confirm = client.clone();
    tokio::spawn(async move {
        while let Some((at, message)) = arrivals.recv().await {
            let id = message.topic.split('/').nth(1).unwrap();
            let copy = usize::from_str_radix(&id[2..10], 16).unwrap();
            let topic = format!("zigbee2mqtt/salon/plafonnier {copy}");
            confirm.publish(topic, QoS::AtMostOnce, false, message.payload).await.unwrap();
            commands.send(at).unwrap();
        }
    });
    (client, received)
}

/// La valeur que 95 % des mesures ne dépassent pas.
fn p95(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() * 95 / 100]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn the_home_stays_light_and_fast() {
    let folder = Folder(std::env::temp_dir().join(format!("rusty-home-{}-performance", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let port = free_port();
    let mut mosquitto = Command::new("mosquitto");
    // Sans ce réglage, Mosquitto retient lui-même les messages jusqu'à 40 ms.
    let settings = folder.0.join("mosquitto.conf");
    std::fs::write(&settings, format!("listener {port} 127.0.0.1\nallow_anonymous true\nset_tcp_nodelay true\n"))
        .unwrap();
    mosquitto.arg("-c").arg(settings);
    let mut broker = Running(mosquitto.spawn().unwrap());
    sleep(Duration::from_millis(300)).await;
    assert!(broker.0.try_wait().unwrap().is_none(), "Mosquitto s'est arrêté");
    let (zigbee, mut commands) = fake_zigbee2mqtt(port);

    let (server, url, code) = start_server(port, &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (status, cookie) = http(&url, "POST", "setup", "", &person).await;
    assert_eq!(status, 204);
    let is_full = |message: &Value| message["home"]["devices"].as_array().is_some_and(|devices| !devices.is_empty());
    let snapshot = wait_for(&mut open(&url, &cookie).await.unwrap(), is_full).await;
    let devices = snapshot["home"]["devices"].as_array().unwrap();
    let entities: usize = devices.iter().map(|device| device["capabilities"].as_array().unwrap().len()).sum();
    drop(server);

    // Du lancement à l'écran complet, comme après une coupure de courant.
    let begin = Instant::now();
    let (server, url, _) = start_server(port, &folder, false);
    let mut screen = open(&url, &cookie).await.unwrap();
    wait_for(&mut screen, is_full).await;
    let start = begin.elapsed();
    sleep(Duration::from_secs(1)).await;
    let idle = server.memory_mb();

    // Les capteurs parlent sans arrêt et les autres écrans suivent.
    for _ in 1..SCREENS {
        let mut other = open(&url, &cookie).await.unwrap();
        tokio::spawn(async move { while other.next().await.is_some() {} });
    }
    let sensors = tokio::spawn(async move {
        for step in (0..150_u8).cycle() {
            let topic = format!("zigbee2mqtt/meteo {}", usize::from(step) % COPIES);
            let payload = json!({"temperature": 20.0 + f64::from(step % 50) / 10.0, "humidity": 48});
            zigbee.publish(topic, QoS::AtMostOnce, false, payload.to_string()).await.unwrap();
            sleep(Duration::from_millis(5)).await;
        }
    });
    let (mut sent, mut confirmed) = (Vec::new(), Vec::new());
    for step in 0..COMMANDS {
        let id = format!("0x{:08x}{:08x}", step % COPIES, 1);
        let on = (step / COPIES).is_multiple_of(2);
        let command = json!({"device": id, "command": "set_power", "value": on});
        let begin = Instant::now();
        screen.send(Message::text(command.to_string())).await.unwrap();
        let arrival = timeout(Duration::from_secs(5), commands.recv()).await.unwrap().unwrap();
        sent.push(arrival - begin);
        wait_for(&mut screen, |message| {
            message["event"]["event"] == "command_updated"
                && message["event"]["data"]["status"]["status"] == "confirmed"
        })
        .await;
        confirmed.push(begin.elapsed());
    }
    sensors.abort();
    let busy = server.memory_mb();

    for _ in 0..4 {
        let login = || http(&url, "POST", "session", "", &person);
        let ((first, _), (second, _)) = tokio::join!(login(), login());
        assert_eq!((first, second), (204, 204));
    }
    sleep(Duration::from_secs(1)).await;
    let signed_in = server.memory_mb();

    let (sent, confirmed) = (p95(sent), p95(confirmed));
    println!("Entités                     {entities}");
    println!("Démarrage, écran complet    {start:.0?}");
    println!("Mémoire au repos            {idle:.1} Mo");
    println!("Mémoire sous charge         {busy:.1} Mo");
    println!("Mémoire après 8 connexions  {signed_in:.1} Mo");
    println!("Appui, commande envoyée     {sent:.2?} (p95)");
    println!("Appui, commande confirmée   {confirmed:.2?} (p95)");
    assert!(entities >= 500);
    assert!(start < START_MAX, "démarrage trop lent");
    assert!(idle.max(busy).max(signed_in) < MEMORY_MAX_MB, "trop de mémoire");
    assert!(sent < LATENCY_MAX && confirmed < 2 * LATENCY_MAX, "commandes trop lentes");
}
