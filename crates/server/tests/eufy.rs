//! Le programme réel, l'extension eufy et un service eufy simulé : la connexion au
//! compte, puis un aspirateur derrière un courtier qui demande un certificat.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::Request;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::SinkExt;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use rustls::server::WebPkiClientVerifier;
use rustls_pki_types::PrivateKeyDer;
use serde_json::{Value, json};
use support::{
    Folder, Socket, built_simulated, free_port, http, install, open, read, start_broker, start_server_with, wait_for,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

const EMAIL: &str = "alice@maison.example";
const PASSWORD: &str = " mot eufy ";
const ROBOT: &str = "eufy:AAA111";
const ASKED: &str = "cmd/eufy_home/T2351/AAA111/req";
const TOLD: &str = "cmd/eufy_home/T2351/AAA111/res";
const MAP: &str = "biz/eufy_home/T2351/AAA111/res";
const ACCOUNT: &str = "extensions/eufy/account";

/// Ce que sait le service.
struct Service {
    /// Où le courtier parle en TLS, qui le garantit, et de quoi s'y présenter.
    broker: u16,
    authority: String,
    certificate: String,
    key: String,
    /// Le nombre de jetons donnés. Seul le dernier ouvre la liste.
    given: u32,
    /// Le jeton de la liste ne vaut plus.
    old: bool,
    /// Le service ne veut plus de ce compte.
    revoked: bool,
    lists: u32,
    /// Ce que l'aspirateur a reçu.
    orders: Vec<u8>,
    /// Il refuse ce qu'on lui demande.
    stubborn: bool,
}

type Shared = Arc<Mutex<Service>>;

impl Service {
    fn answer(&mut self, path: &str, header: impl Fn(&str) -> String, body: &Bytes) -> Value {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        match path {
            "/v1/user/email/login" => {
                assert_eq!(body["client_id"], "eufyhome-app");
                if body["email"] != EMAIL || body["password"] != PASSWORD {
                    return json!({"res_code": 0, "message": "Password length error"});
                }
                json!({"res_code": 1, "access_token": "court"})
            }
            "/v1/user/user_center_info" if self.revoked => {
                json!({"res_code": 401, "message": "", "user_center_id": "", "user_center_token": ""})
            }
            "/v1/user/user_center_info" => {
                assert_eq!(header("token"), "court");
                self.given += 1;
                self.old = false;
                json!({"res_code": 1, "user_center_id": "moi", "user_center_token": format!("centre{}", self.given)})
            }
            _ if self.revoked || self.old || header("x-auth-token") != format!("centre{}", self.given) => {
                json!({"code": 401, "msg": "token error"})
            }
            "/app/devicemanage/get_user_mqtt_info" => json!({"code": 0, "data": {
                "endpoint_addr": format!("127.0.0.1:{}", self.broker), "thing_name": "moi-eufy_home",
                "certificate_pem": self.certificate, "private_key": self.key, "aws_root_ca1_pem": self.authority,
            }}),
            "/app/devicerelation/get_device_list" => {
                self.lists += 1;
                json!({"code": 0, "data": {"devices": [
                    {"device": {"device_sn": "AAA111", "device_model": "T2351", "alias_name": "Robert",
                        "dps": {"153": doing(3), "163": "87"}}},
                    {"device": {"device_sn": "BBB222", "device_model": "T2118", "dps": {}}},
                ]}})
            }
            _ => panic!("demande inconnue : {path} {body}"),
        }
    }
}

/// Un état de l'aspirateur : 3 à sa base, 5 en train de nettoyer, 7 sur le retour.
fn doing(state: u8) -> String {
    STANDARD.encode([2, 0x10, state])
}

/// La cuisine et le salon d'une carte, comme les donne l'aspirateur.
fn rooms() -> String {
    let room = |id: u8, name: &str| {
        let text = [&[8, id, 0x12, u8::try_from(name.len()).unwrap()], name.as_bytes()].concat();
        [&[0x12, u8::try_from(text.len()).unwrap()], &text[..]].concat()
    };
    let table = [vec![8, 7], room(3, "Cuisine"), room(4, "Salon")].concat();
    let length = u8::try_from(table.len()).unwrap();
    STANDARD.encode([&[length + 2, 10, length], &table[..]].concat())
}

/// Un morceau de carte, avec sa longueur.
fn piece(channel: u8, body: &[u8]) -> String {
    let length = u8::try_from(body.len()).unwrap();
    let data: String = [&[length], body].concat().iter().map(|byte| format!("{byte:02x}")).collect();
    let data = json!({"channel_id": channel, "clear_type": 0, "data_type": 0, "offset": 0, "len": 1, "data": data});
    json!({"head": {}, "payload": json!({"protocol": 41, "data": data}).to_string()}).to_string()
}

/// Un nettoyage en pause.
fn paused() -> String {
    STANDARD.encode([6, 0x10, 5, 0x32, 2, 8, 1])
}

/// Chiffre ce qui va au courtier, et n'accepte que ce certificat.
async fn encrypt(broker: u16, client: &rcgen::Certificate) -> (u16, String) {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let key = PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
    #[expect(deprecated, reason = "le même choix que le programme")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut known = rustls::RootCertStore::empty();
    known.add(client.der().clone()).unwrap();
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(known), Arc::clone(&provider)).build().unwrap();
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                // L'arrêt du programme coupe la connexion n'importe où.
                let Ok(mut outside) = acceptor.accept(stream).await else { return };
                let mut inside = TcpStream::connect(("127.0.0.1", broker)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut outside, &mut inside).await;
            });
        }
    });
    (port, made.cert.pem())
}

/// Le service et son aspirateur. Rend aussi le port du service.
async fn serve(broker: u16) -> (Shared, u16) {
    let client = rcgen::generate_simple_self_signed(["moi".to_owned()]).unwrap();
    let (encrypted, authority) = encrypt(broker, &client.cert).await;
    let service = Arc::new(Mutex::new(Service {
        broker: encrypted,
        authority,
        certificate: client.cert.pem(),
        key: client.signing_key.serialize_pem(),
        given: 0,
        old: false,
        revoked: false,
        lists: 0,
        orders: Vec::new(),
        stubborn: false,
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = Arc::clone(&service);
    let app = Router::new().fallback(move |request: Request| async move {
        let (head, body) = request.into_parts();
        let body = to_bytes(body, 100_000).await.unwrap();
        let header = |name: &str| head.headers.get(name).map_or("", |value| value.to_str().unwrap()).to_owned();
        shared.lock().unwrap().answer(head.uri.path(), header, &body).to_string()
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    tokio::spawn(robot(broker, Arc::clone(&service)));
    (service, port)
}

/// Fait ce que le courtier demande à l'aspirateur, et le raconte.
async fn robot(broker: u16, service: Shared) {
    let (client, mut events) = AsyncClient::new(MqttOptions::new("aspirateur", "127.0.0.1", broker), 16);
    client.subscribe(ASKED, QoS::AtLeastOnce).await.unwrap();
    let mut state = doing(3);
    while let Ok(event) = events.poll().await {
        let Event::Incoming(Packet::Publish(message)) = event else { continue };
        let whole: Value = serde_json::from_slice(&message.payload).unwrap();
        let payload: Value = serde_json::from_str(whole["payload"].as_str().unwrap()).unwrap();
        assert_eq!((&payload["device_sn"], &payload["account_id"]), (&json!("AAA111"), &json!("moi")));
        if let Some(asked) = payload["data"]["153"].as_str() {
            // La seconde demande apporte la carte : deux cases de 50 cm, et lui dans la seconde.
            if STANDARD.decode(asked).unwrap().ends_with(&[0x10, 1]) {
                let plan = piece(4, &[8, 7, 0x18, 2, 0x20, 1, 0x28, 50, 0x3a, 2, 3 << 2 | 2, 4 << 2 | 2, 0x40, 2]);
                client.publish(MAP, QoS::AtLeastOnce, false, plan).await.unwrap();
                client.publish(MAP, QoS::AtLeastOnce, false, piece(7, &[10, 2, 8, 100])).await.unwrap();
            }
            continue;
        }
        if let Some(order) = payload["data"]["152"].as_str() {
            let order = STANDARD.decode(order).unwrap();
            // Il répète la commande qu'il refuse, puis le dit.
            let mut refusal = [&order[1..], &[0x18, 1]].concat();
            refusal.insert(0, u8::try_from(refusal.len()).unwrap());
            // Sans premier champ, la commande est la première : nettoyer.
            let order = if order[1] == 8 { order[2] } else { 0 };
            let stubborn = {
                let mut service = service.lock().unwrap();
                service.orders.push(order);
                service.stubborn
            };
            if stubborn {
                let told = json!({"payload": {"data": {"152": STANDARD.encode(refusal)}}}).to_string();
                client.publish(TOLD, QoS::AtLeastOnce, false, told).await.unwrap();
                continue;
            }
            state = match order {
                0 | 1 | 14 => doing(5),
                6 => doing(7),
                13 => paused(),
                other => panic!("commande inconnue : {other}"),
            };
        }
        let inner = json!({"head": {}, "payload": {"protocol": 2, "data": {"153": state, "163": "64", "165": rooms(), "173": "BCoCCEw="}}});
        let told = json!({"head": {}, "payload": inner.to_string()}).to_string();
        client.publish(TOLD, QoS::AtLeastOnce, false, told).await.unwrap();
    }
}

/// L'extension, dont les adresses mènent au service simulé. Un programme compilé ne
/// change pas de longueur : des zéros comblent la différence.
fn program(port: u16, broker: u16) -> Vec<u8> {
    let mut program = built_simulated("extensions/eufy", "eufy");
    for (from, scheme, port) in [
        ("https://home-api.eufylife.com", "http://", port),
        ("https://api.eufylife.com", "http://", port),
        ("https://aiot-clean-api-pr.eufylife.com", "http://", port),
        ("tls://*.anker.com:8883", "tls://", broker),
    ] {
        let end = format!("177.0.0.1:{port}");
        let to = format!("{scheme}{}{end}", "0".repeat(from.len() - scheme.len() - end.len()));
        let mut found = 0;
        while let Some(at) = program.windows(from.len()).position(|part| part == from.as_bytes()) {
            program[at..at + to.len()].copy_from_slice(to.as_bytes());
            found += 1;
        }
        assert!(found > 0, "{from}");
    }
    program
}

/// Commande l'aspirateur et rend la fin de la commande.
async fn order(screen: &mut Socket, value: &str) -> Value {
    let request = json!({"device": ROBOT, "command": "set_vacuum", "value": value});
    screen.send(Message::text(request.to_string())).await.unwrap();
    let end = wait_for(screen, |message| {
        let status = &message["event"]["data"]["status"]["status"];
        message["event"]["device"] == ROBOT && (status == "confirmed" || status == "failed")
    })
    .await;
    end["event"]["data"]["status"]["status"].clone()
}

/// Attend un état envoyé à l'ouverture d'une connexion.
async fn state(url: &str, cookie: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    timeout(Duration::from_secs(40), async {
        loop {
            let mut screen = open(url, cookie).await.unwrap();
            let snapshot = wait_for(&mut screen, |message| message["type"] == "snapshot").await;
            if wanted(&snapshot) {
                return snapshot;
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap()
}

/// L'aspirateur répond, et dit ce qu'il fait.
fn says(what: &'static str) -> impl Fn(&Value) -> bool {
    move |message| {
        let states = message["states"][ROBOT].to_string();
        states.contains(&format!("\"{what}\"")) && states.contains("64") && !away(message)
    }
}

/// La valeur d'un réglage de l'aspirateur.
fn setting(message: &Value, id: &str) -> Value {
    let controls = message["controls"][ROBOT].as_array().cloned().unwrap_or_default();
    controls.into_iter().find(|control| control["id"] == id).map_or(Value::Null, |mut control| control["value"].take())
}

fn away(message: &Value) -> bool {
    message["unavailable"].as_array().is_some_and(|all| !all.is_empty())
}

async fn linked(url: &str, cookie: &str, password: &str) -> u16 {
    let fields = json!({"fields": {"email": EMAIL, "password": password}});
    let (mut status, _) = http(url, "POST", ACCOUNT, cookie, &fields).await;
    for _ in 0..100 {
        if status != 202 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
        status = http(url, "PUT", ACCOUNT, cookie, &json!({"waiting": true})).await.0;
    }
    status
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2 et Mosquitto"]
async fn a_eufy_robot_is_linked_and_driven() {
    let folder = Folder::new("eufy");
    let broker = free_port();
    let _broker = start_broker(broker, &folder).await;
    let (service, port) = serve(broker).await;
    let encrypted = service.lock().unwrap().broker;
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &program(port, encrypted)).await;
    let account = async |url: &str| read(url, "extensions", &cookie).await[0]["account"].clone();
    assert_eq!(account(&url).await, "missing");

    assert_eq!(linked(&url, &cookie, "autre").await, 422);
    assert_eq!(account(&url).await, "missing");
    assert_eq!(linked(&url, &cookie, PASSWORD).await, 204);
    assert_eq!(account(&url).await, "linked");
    let home = state(&url, &cookie, says("docked")).await;
    let devices = home["home"]["devices"].as_array().unwrap();
    assert_eq!((devices.len(), &devices[0]["name"]), (1, &json!("Robert")));

    let mut screen = open(&url, &cookie).await.unwrap();
    for value in ["clean", "pause", "clean", "dock"] {
        assert_eq!(order(&mut screen, value).await, "confirmed", "{value}");
    }
    // Un nettoyage en pause reprend, il ne recommence pas.
    assert_eq!(service.lock().unwrap().orders, [0, 13, 14, 6]);

    // Une pièce choisie se nettoie, puis le choix s'efface.
    state(&url, &cookie, |message| setting(message, "here") == "Salon").await;
    state(&url, &cookie, |message| setting(message, "clean-water") == "76 %").await;
    let adjust = json!({"device": ROBOT, "control": "room-3", "value": true});
    screen.send(Message::text(adjust.to_string())).await.unwrap();
    state(&url, &cookie, |message| setting(message, "room-3") == true).await;
    let adjust = json!({"device": ROBOT, "control": "clean"});
    screen.send(Message::text(adjust.to_string())).await.unwrap();
    state(&url, &cookie, says("cleaning")).await;
    state(&url, &cookie, |message| setting(message, "room-3") == false).await;
    assert_eq!(service.lock().unwrap().orders.pop(), Some(1));
    let mut screen = open(&url, &cookie).await.unwrap();
    assert_eq!(order(&mut screen, "dock").await, "confirmed");

    // Après un redémarrage, la personne n'a rien à refaire, même avec un vieux jeton.
    drop(server);
    service.lock().unwrap().old = true;
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    sleep(Duration::from_secs(4)).await;
    state(&url, &cookie, says("returning")).await;
    timeout(Duration::from_secs(20), async {
        while service.lock().unwrap().lists < 2 {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(service.lock().unwrap().given, 2);
    let mut screen = open(&url, &cookie).await.unwrap();
    assert_eq!(order(&mut screen, "clean").await, "confirmed");

    // Un refus de l'aspirateur arrive à la personne.
    service.lock().unwrap().stubborn = true;
    assert_eq!(order(&mut screen, "dock").await, "failed");
    state(&url, &cookie, says("cleaning")).await;

    // eufy ne veut plus du compte : l'aspirateur répond encore par le courtier.
    // La mémoire d'une extension arrive sur le disque en dix secondes au plus.
    sleep(Duration::from_secs(11)).await;
    service.lock().unwrap().revoked = true;
    drop(_server);
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, says("cleaning")).await;
    assert_eq!(account(&url).await, "expired");
    service.lock().unwrap().revoked = false;
    assert_eq!(linked(&url, &cookie, PASSWORD).await, 204);
    assert_eq!(account(&url).await, "linked");
    state(&url, &cookie, says("cleaning")).await;

    // Ni le mot de passe ni les jetons ne vont dans le journal.
    let logs = read(&url, "logs", &cookie).await.to_string();
    for secret in [PASSWORD.trim(), EMAIL, "court\"", "centre", "PRIVATE"] {
        assert!(!logs.contains(secret), "{secret}");
    }

    // Oublié, le compte emporte ses appareils.
    assert_eq!(http(&url, "DELETE", ACCOUNT, &cookie, &Value::Null).await.0, 204);
    state(&url, &cookie, |message| message["home"]["devices"].as_array().unwrap().is_empty()).await;
    assert_eq!(account(&url).await, "missing");
}
