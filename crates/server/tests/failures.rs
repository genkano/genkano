//! Les pannes d'une vraie maison : courtier coupé, Zigbee2MQTT arrêté, appareil
//! muet et coupure de courant.
//!
//! `cargo test -p rusty-home-server --test failures -- --ignored`, avec
//! `mosquitto` installé.
#![allow(clippy::unwrap_used)]

mod support;

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::SinkExt;
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::{Value, json};
use support::{Folder, Running, Socket, free_port, http, open, read, start_broker, start_server, wait_for};
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tokio_tungstenite::tungstenite::Message;

const LAMP: &str = "0x0000000000000001";
const STATE: &str = "zigbee2mqtt/bridge/state";

/// Joue Zigbee2MQTT et sa lampe. Disparaît sans prévenir quand il est détruit :
/// le courtier annonce alors son absence, comme pour le vrai.
struct FakeZigbee2mqtt {
    /// La lampe ne reçoit plus rien.
    deaf: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for FakeZigbee2mqtt {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeZigbee2mqtt {
    /// `on` est l'état de la lampe au démarrage.
    fn start(port: u16, mut on: bool) -> Self {
        let deaf = Arc::new(AtomicBool::new(false));
        let mut options = MqttOptions::new("zigbee2mqtt", "127.0.0.1", port);
        options.set_max_packet_size(1 << 20, 1 << 20);
        options.set_last_will(LastWill::new(STATE, r#"{"state":"offline"}"#, QoS::AtLeastOnce, true));
        let lamp_is_deaf = Arc::clone(&deaf);
        let task = tokio::spawn(async move {
            let (client, mut events) = AsyncClient::new(options, 64);
            loop {
                match events.poll().await {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        client.subscribe(format!("zigbee2mqtt/{LAMP}/+"), QoS::AtLeastOnce).await.unwrap();
                        let devices = include_str!("../../zigbee/tests/devices.json");
                        client.publish("zigbee2mqtt/bridge/devices", QoS::AtLeastOnce, true, devices).await.unwrap();
                        client.publish(STATE, QoS::AtLeastOnce, true, r#"{"state":"online"}"#).await.unwrap();
                    }
                    Ok(Event::Incoming(Packet::Publish(message))) => {
                        if lamp_is_deaf.load(Ordering::Relaxed) {
                            continue;
                        }
                        if message.topic.ends_with("/set") {
                            on = serde_json::from_slice::<Value>(&message.payload).unwrap()["state"] == "ON";
                        }
                        let state = json!({"state": if on { "ON" } else { "OFF" }}).to_string();
                        client.publish("zigbee2mqtt/salon/plafonnier", QoS::AtLeastOnce, false, state).await.unwrap();
                    }
                    Ok(_) => {}
                    Err(_) => sleep(Duration::from_millis(50)).await,
                }
            }
        });
        Self { deaf, task }
    }
}

async fn create_account(url: &str, code: &str) -> String {
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (status, cookie) = http(url, "POST", "setup", "", &person).await;
    assert_eq!(status, 204);
    cookie
}

/// Un écran ouvert sur une maison où tout fonctionne.
async fn ready_screen(url: &str, cookie: &str) -> Socket {
    let mut screen = open(url, cookie).await.unwrap();
    set_lamp(&mut screen, true).await;
    screen
}

/// Attend que la lampe soit joignable avec cette valeur, par l'état complet ou
/// par les changements qui suivent.
async fn lamp_is(screen: &mut Socket, on: bool) {
    let power = json!({"capability": "power", "value": on});
    wait_for(screen, |message| {
        let listed = message["states"][LAMP].as_array().is_some_and(|states| states.contains(&power));
        (message["offline"] == json!([]) && listed)
            || (message["event"]["device"] == LAMP && message["event"]["data"] == power)
    })
    .await;
}

async fn online(screen: &mut Socket, wanted: bool) {
    let offline = if wanted { json!([]) } else { json!(["zigbee"]) };
    wait_for(screen, |message| message["offline"] == offline).await;
}

async fn press(screen: &mut Socket, on: bool) {
    let command = json!({"device": LAMP, "command": "set_power", "value": on});
    screen.send(Message::text(command.to_string())).await.unwrap();
}

/// La fin de la prochaine commande : confirmée, ou la raison de l'échec.
async fn outcome(screen: &mut Socket) -> Result<(), String> {
    let done = wait_for(screen, |message| {
        let status = &message["event"]["data"]["status"]["status"];
        status == "confirmed" || status == "failed"
    })
    .await;
    match done["event"]["data"]["status"]["reason"].as_str() {
        None => Ok(()),
        Some(reason) => Err(reason.to_owned()),
    }
}

/// Appuie jusqu'à la confirmation : au démarrage, les appareils arrivent après l'écran.
async fn set_lamp(screen: &mut Socket, on: bool) {
    wait_for(screen, |message| message["states"][LAMP].is_array() || message["event"]["device"] == LAMP).await;
    press(screen, on).await;
    assert_eq!(outcome(screen).await, Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn the_home_recovers_when_the_broker_comes_back() {
    let folder = Folder::new("courtier");
    let port = free_port();
    let broker = start_broker(port, &folder).await;
    let _zigbee = FakeZigbee2mqtt::start(port, false);
    let (_server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;

    drop(broker);
    online(&mut screen, false).await;
    // La commande échoue tout de suite, et non plus tard quand on ne l'attend plus.
    let begin = Instant::now();
    press(&mut screen, false).await;
    assert!(outcome(&mut screen).await.unwrap_err().contains("joignable"));
    assert!(begin.elapsed() < Duration::from_secs(1));

    let _broker = start_broker(port, &folder).await;
    online(&mut screen, true).await;
    // La commande refusée pendant la coupure n'a pas été exécutée en retard.
    lamp_is(&mut open(&url, &cookie).await.unwrap(), true).await;
    press(&mut screen, false).await;
    assert_eq!(outcome(&mut screen).await, Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn the_home_recovers_when_zigbee2mqtt_restarts() {
    let folder = Folder::new("zigbee2mqtt");
    let port = free_port();
    let _broker = start_broker(port, &folder).await;
    let zigbee = FakeZigbee2mqtt::start(port, false);
    let (_server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;

    drop(zigbee);
    online(&mut screen, false).await;
    press(&mut screen, false).await;
    assert!(outcome(&mut screen).await.is_err());

    // Quelqu'un a éteint la lampe pendant l'arrêt : l'écran doit le voir seul.
    let _zigbee = FakeZigbee2mqtt::start(port, false);
    online(&mut screen, true).await;
    lamp_is(&mut screen, false).await;
}

/// Fige un programme (`STOP`) ou le relance (`CONT`).
fn signal(program: &Running, name: &str) {
    let sent = Command::new("kill").args([&format!("-{name}"), &program.0.id().to_string()]).status().unwrap();
    assert!(sent.success());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn an_unplugged_network_is_noticed() {
    let folder = Folder::new("reseau");
    let port = free_port();
    let broker = start_broker(port, &folder).await;
    let _zigbee = FakeZigbee2mqtt::start(port, false);
    let (_server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;

    // Comme avec un câble débranché, la connexion reste ouverte mais muette.
    signal(&broker, "STOP");
    online(&mut screen, false).await;
    signal(&broker, "CONT");
    online(&mut screen, true).await;
    press(&mut screen, false).await;
    assert_eq!(outcome(&mut screen).await, Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn no_command_waits_forever() {
    let folder = Folder::new("muet");
    let port = free_port();
    let broker = start_broker(port, &folder).await;
    let zigbee = FakeZigbee2mqtt::start(port, false);
    let (_server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;

    // La lampe ne répond plus, puis le courtier tombe avant l'échéance.
    zigbee.deaf.store(true, Ordering::Relaxed);
    press(&mut screen, false).await;
    wait_for(&mut screen, |message| message["event"]["data"]["status"]["status"] == "sent").await;
    drop(broker);
    assert!(outcome(&mut screen).await.unwrap_err().contains("confirmé"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn a_trace_names_the_silent_lamp() {
    let folder = Folder::new("trace");
    let port = free_port();
    let _broker = start_broker(port, &folder).await;
    let zigbee = FakeZigbee2mqtt::start(port, false);
    let (_server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;
    let automation = json!({
        "name": "Éteindre au départ",
        "triggers": [{"on": "presence", "home": false}],
        "actions": [{"do": "command", "device": LAMP, "command": "set_power", "value": false}]
    });
    assert_eq!(http(&url, "POST", "automations", &cookie, &automation).await.0, 201);
    zigbee.deaf.store(true, Ordering::Relaxed);
    assert_eq!(http(&url, "PUT", "presence", &cookie, &json!({"home": false})).await.0, 204);
    let reason = outcome(&mut screen).await.unwrap_err();
    let traces = read(&url, "automations/1/traces", &cookie).await;
    assert_eq!((&traces[0]["outcome"], &traces[0]["trigger"]), (&json!("finished"), &json!(0)));
    assert_eq!(traces[0]["steps"][0]["problems"], json!([{"device": LAMP, "reason": reason}]));
    assert_eq!(traces.as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn the_zigbee_extension_can_be_stopped_but_not_removed() {
    let folder = Folder::new("extension");
    let port = free_port();
    let _broker = start_broker(port, &folder).await;
    let _zigbee = FakeZigbee2mqtt::start(port, false);
    let (server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;
    let listed = read(&url, "extensions", &cookie).await;
    assert_eq!((&listed[0]["id"], &listed[0]["shipped"]), (&json!("zigbee"), &json!(true)));
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let none = json!(null);
    assert_eq!(http(&url, "DELETE", "extensions/zigbee", &cookie, &none).await.0, 409);

    let mut choice = json!({"permissions": listed[0]["permissions"], "devices": "all", "enabled": false});
    assert!(http(&url, "PUT", "extensions/zigbee", &cookie, &choice).await.0 < 300);
    let gone = |message: &Value| message["home"]["devices"] == json!([]) && message["network"].is_null();
    // Rien ne manque : la personne l'a voulu.
    assert_eq!(wait_for(&mut screen, gone).await["offline"], json!([]));
    assert_eq!(http(&url, "PUT", "network", &cookie, &json!({"open": true})).await.0, 404);
    drop(server);

    // Le choix reste après un redémarrage, jusqu'au prochain.
    let (_server, url, _) = start_server(port, &folder, false);
    let mut screen = open(&url, &cookie).await.unwrap();
    wait_for(&mut screen, |message| gone(message) && message["offline"] == json!([])).await;
    choice["enabled"] = json!(true);
    assert!(http(&url, "PUT", "extensions/zigbee", &cookie, &choice).await.0 < 300);
    set_lamp(&mut screen, true).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn a_power_cut_loses_nothing() {
    let folder = Folder::new("courant");
    let port = free_port();
    let broker = start_broker(port, &folder).await;
    let zigbee = FakeZigbee2mqtt::start(port, false);
    let (server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;
    let plan = json!({
        "revision": 0,
        "floors": [{"id": "rdc", "name": "Rez-de-chaussée", "width": 500, "length": 500, "rooms": [
            {"id": "salon", "name": "Salon", "area": {"x": 0, "y": 0, "width": 300, "length": 300}}
        ]}],
        "placements": {LAMP: {"room": "salon", "position": {"x": 10, "y": 20}}}
    });
    assert_eq!(http(&url, "PUT", "plan", &cookie, &plan).await.0, 204);
    wait_for(&mut screen, |message| message["revision"] == 1).await;
    // Le plan vient d'être enregistré : tout s'arrête sans prévenir.
    drop((server, zigbee, broker));

    // Au retour du courant, le serveur est prêt avant le courtier.
    let (_server, url, _) = start_server(port, &folder, false);
    let mut screen = open(&url, &cookie).await.unwrap();
    let first = wait_for(&mut screen, |message| message["type"] == "snapshot").await;
    assert_eq!((&first["offline"], &first["revision"]), (&json!(["zigbee"]), &json!(1)));
    assert_eq!(first["home"]["floors"][0]["rooms"][0]["id"], "salon");

    let _broker = start_broker(port, &folder).await;
    let _zigbee = FakeZigbee2mqtt::start(port, true);
    let placed = |message: &Value| {
        let devices = message["home"]["devices"].as_array();
        devices.is_some_and(|all| all.iter().any(|one| one["id"] == LAMP && one["placement"]["room"] == "salon"))
    };
    wait_for(&mut screen, placed).await;
    lamp_is(&mut screen, true).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande mosquitto"]
async fn a_power_cut_does_not_forget_the_lamp() {
    let folder = Folder::new("reprise");
    let port = free_port();
    let broker = start_broker(port, &folder).await;
    let zigbee = FakeZigbee2mqtt::start(port, false);
    let (server, url, code) = start_server(port, &folder, true);
    let cookie = create_account(&url, &code).await;
    let mut screen = ready_screen(&url, &cookie).await;
    press(&mut screen, false).await;
    assert_eq!(outcome(&mut screen).await, Ok(()));
    let automation = json!({
        "name": "Éteindre après un moment",
        "triggers": [{"on": "state", "device": LAMP, "test": {"comparison": "equal", "capability": "power", "value": true}}],
        "actions": [
            {"do": "wait", "seconds": 2},
            {"do": "command", "device": LAMP, "command": "set_power", "value": false}
        ]
    });
    let (status, answer) = http(&url, "POST", "automations", &cookie, &automation).await;
    assert!(status < 300, "{status} {answer}");
    press(&mut screen, true).await;
    assert_eq!(outcome(&mut screen).await, Ok(()));
    // Le temps d'écrire l'attente, puis tout s'arrête sans prévenir.
    sleep(Duration::from_millis(500)).await;
    drop((server, zigbee, broker));
    sleep(Duration::from_secs(2)).await;

    // L'attente s'est finie pendant la coupure, mais la lampe n'est pas encore là.
    let (_server, url, _) = start_server(port, &folder, false);
    let mut screen = open(&url, &cookie).await.unwrap();
    wait_for(&mut screen, |message| message["type"] == "snapshot").await;
    let _broker = start_broker(port, &folder).await;
    let _zigbee = FakeZigbee2mqtt::start(port, true);
    let back = Instant::now();
    lamp_is(&mut screen, true).await;
    lamp_is(&mut screen, false).await;
    assert!(back.elapsed() > Duration::from_secs(9), "les appareils ont le temps de répondre");
}

#[test]
fn a_damaged_database_is_explained_and_kept() {
    let folder = Folder::new("donnees");
    let path = folder.0.join("maison.db");
    let damaged = "ceci n'est pas une base de données ".repeat(200);
    std::fs::write(&path, &damaged).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rusty-home"));
    command.args(["--address", "127.0.0.1:0", "--zigbee2mqtt", "127.0.0.1:1", "--data"]).arg(&path);
    let mut server = Running(command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = server.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "le serveur aurait dû s'arrêter");
        std::thread::sleep(Duration::from_millis(20));
    };
    let explained = std::io::read_to_string(server.0.stderr.take().unwrap()).unwrap();
    assert!(!status.success() && explained.contains("maison.db"), "{explained}");
    assert!(!explained.contains("panicked"), "{explained}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
}
