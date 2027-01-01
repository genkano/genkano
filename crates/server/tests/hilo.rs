//! Le programme réel, l'extension Hilo et un service Hilo simulé : compte, liste
//! des appareils, connexion ouverte et valeurs.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::Query;
use axum::http::Uri;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Folder, Socket, built, exchange, http, install, open, read, start_server_with, wait_for};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const END: char = '\u{1e}';

/// Ce que sait le service.
struct Service {
    port: u16,
    /// Le nombre de jetons donnés. Seul le dernier est bon.
    given: u32,
    /// Le service ne veut plus de ce compte.
    revoked: bool,
    /// Le prochain jeton présenté est déjà fini.
    early: bool,
    target: f64,
    on: bool,
    asked: Vec<String>,
    /// Ce que le service annonce sur la connexion ouverte.
    news: broadcast::Sender<Value>,
}

type Shared = Arc<Mutex<Service>>;

/// Ce que porte une adresse.
fn query(url: &str) -> BTreeMap<String, String> {
    Query::try_from_uri(&url.parse::<Uri>().unwrap()).unwrap().0
}

async fn serve() -> Shared {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let service = Arc::new(Mutex::new(Service {
        port: listener.local_addr().unwrap().port(),
        given: 0,
        revoked: false,
        early: false,
        target: 21.0,
        on: false,
        asked: Vec::new(),
        news: broadcast::channel(8).0,
    }));
    let shared = Arc::clone(&service);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(talk(stream, Arc::clone(&shared)));
        }
    });
    service
}

async fn talk(mut stream: TcpStream, service: Shared) {
    // Le début de la demande dit si c'est une connexion à garder ouverte.
    let mut start = [0; 16];
    while stream.peek(&mut start).await.unwrap_or(16) < start.len() {
        tokio::task::yield_now().await;
    }
    if start.starts_with(b"GET /client/?") {
        return live(stream, service).await;
    }
    let mut request = Vec::new();
    loop {
        let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") else {
            if stream.read_buf(&mut request).await.unwrap_or(0) == 0 {
                return;
            }
            continue;
        };
        let head = String::from_utf8(request[..end].to_vec()).unwrap();
        let (line, headers) = head.split_once("\r\n").unwrap();
        let headers: BTreeMap<_, _> = headers.lines().filter_map(|line| line.split_once(": ")).collect();
        let length: usize = headers.get("content-length").map_or(0, |length| length.parse().unwrap());
        while request.len() < end + 4 + length {
            assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
        }
        let body = String::from_utf8(request[end + 4..end + 4 + length].to_vec()).unwrap();
        request.drain(..end + 4 + length);
        let (status, answer) = service.lock().unwrap().answer(line, &headers, &body);
        let answer = answer.to_string();
        let answer = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\n\r\n{answer}", answer.len());
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
    }
}

impl Service {
    fn answer(&mut self, line: &str, headers: &BTreeMap<&str, &str>, body: &str) -> (u16, Value) {
        let Self { port, given, revoked, .. } = *self;
        let bearer = headers.get("authorization").copied().unwrap_or_default();
        let (method, path) = line.trim_end_matches(" HTTP/1.1").split_once(' ').unwrap();
        self.asked.push(format!("{method} {path} {body}"));
        if path.ends_with("/oauth2/v2.0/token") {
            assert_eq!(bearer, "");
            let form = query(&format!("http://a/?{body}"));
            let good = match form["grant_type"].as_str() {
                "authorization_code" => form["code"] == "le code/1" && form["code_verifier"].len() == 43,
                _ => form["refresh_token"] == format!("durable-{given}") && !revoked,
            };
            if !good {
                return (400, json!({"error": "invalid_grant"}));
            }
            self.given += 1;
            let given = self.given;
            let (access, refresh) = (format!("jeton-{given}"), format!("durable-{given}"));
            return (200, json!({"access_token": access, "expires_in": 3600, "refresh_token": refresh}));
        }
        if path.starts_with("/client/negotiate?hub=devicehub&negotiateVersion=1") {
            assert_eq!(bearer, "Bearer du hub");
            return (200, json!({"connectionToken": "n/1"}));
        }
        if bearer != format!("Bearer jeton-{given}") || revoked || std::mem::take(&mut self.early) {
            return (401, Value::Null);
        }
        match (method, path) {
            ("GET", "/Automation/v1/api/Locations") => (200, json!([{"id": 7, "locationHiloId": "urn:7"}])),
            ("POST", "/DeviceHub/negotiate") => {
                let url = format!("http://127.0.0.2:{port}/client/?hub=devicehub");
                (200, json!({"url": url, "accessToken": "du hub"}))
            }
            ("POST", "/api/digital-twin/v3/graphql") => {
                assert!(body.contains("urn:7"));
                let on = if self.on { "ON" } else { "OFF" };
                let devices = json!([
                    {"hiloId": "h10", "connectionStatus": "CONNECTED", "ambientTemperature": {"value": 20.5},
                        "ambientTempSetpoint": {"value": self.target}, "power": {"value": 1.5, "kind": "KILOWATT"}},
                    {"hiloId": "h11", "connectionStatus": "CONNECTED", "state": on, "level": 40},
                ]);
                (200, json!({"data": {"getLocation": {"devices": devices}}}))
            }
            ("PUT", path) if path.starts_with("/Automation/v1/api/Locations/7/Devices/") => {
                let device = if path == "/Automation/v1/api/Locations/7/Devices/10/Attributes" { 10 } else { 11 };
                let values: BTreeMap<String, Value> = serde_json::from_str(body).unwrap();
                let told = values.iter().map(|(attribute, value)| {
                    match attribute.as_str() {
                        "TargetTemperature" => self.target = value.as_f64().unwrap(),
                        "OnOff" => self.on = value.as_bool().unwrap(),
                        _ => {}
                    }
                    json!({"deviceId": device, "attribute": attribute, "value": value})
                });
                let told: Vec<_> = told.collect();
                let _ = self.news.send(json!(told));
                (200, Value::Null)
            }
            _ => panic!("demande inconnue : {method} {path}"),
        }
    }
}

/// La connexion ouverte : poignée de main, abonnement, puis valeurs.
async fn live(stream: TcpStream, service: Shared) {
    let check = |request: &Request, response: Response| {
        assert_eq!(request.uri().query(), Some("hub=devicehub&id=n%2F1"));
        assert_eq!(request.headers()["authorization"], "Bearer du hub");
        Ok(response)
    };
    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, check).await else { return };
    let call = |target: &str, all: Value| {
        Message::text(format!("{}{END}", json!({"type": 1, "target": target, "arguments": [all]})))
    };
    let mut news = service.lock().unwrap().news.subscribe();
    loop {
        tokio::select! {
            message = socket.next() => {
                let Some(Ok(message)) = message else { return };
                let Message::Text(text) = message else { continue };
                if text.contains("protocol") {
                    socket.send(Message::text(format!("{{}}{END}"))).await.unwrap();
                } else if text.contains("SubscribeToLocation") {
                    let devices = json!([
                        {"id": 10, "hiloId": "h10", "name": "Salon", "type": "Thermostat",
                            "supportedAttributesList": ["Power"]},
                        {"id": 11, "hiloId": "h11", "name": "Lampe", "type": "LightDimmer",
                            "supportedAttributesList": ["OnOff", "Intensity"]},
                    ]);
                    socket.send(call("DeviceListInitialValuesReceived", devices)).await.unwrap();
                }
            }
            told = news.recv() => socket.send(call("DevicesValuesReceived", told.unwrap())).await.unwrap(),
        }
    }
}

/// L'extension, dont les adresses mènent au service simulé. Un programme compilé ne
/// change pas de longueur : des zéros comblent la différence.
fn program(port: u16) -> Vec<u8> {
    let mut program = built("extensions/hilo", "hilo");
    for host in
        ["api.hiloenergie.com", "platform.hiloenergie.com", "connexion.hiloenergie.com", "device.hiloenergie.com"]
    {
        let from = format!("https://{host}");
        // Le service des connexions est un autre serveur, qui ne reçoit pas le jeton.
        let end = format!("177.0.0.{}:{port}", if host.starts_with("device") { 2 } else { 1 });
        let to = format!("http://{}{end}", "0".repeat(from.len() - 7 - end.len()));
        assert_eq!(from.len(), to.len());
        let mut found = 0;
        while let Some(at) = program.windows(from.len()).position(|part| part == from.as_bytes()) {
            program[at..at + to.len()].copy_from_slice(to.as_bytes());
            found += 1;
        }
        assert!(found > 0, "{host}");
    }
    program
}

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

/// Attend un état envoyé à l'ouverture d'une connexion.
async fn state(url: &str, cookie: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    timeout(Duration::from_secs(40), async {
        loop {
            let mut screen = open(url, cookie).await.unwrap();
            let snapshot = wait_for(&mut screen, |message| message["type"] == "snapshot").await;
            if wanted(&snapshot) {
                return snapshot;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap()
}

fn devices(message: &Value) -> Vec<&str> {
    message["home"]["devices"].as_array().unwrap().iter().map(|device| device["id"].as_str().unwrap()).collect()
}

/// Les deux appareils ont leurs valeurs.
fn ready(message: &Value) -> bool {
    let known = |id: &str| message["states"][id].as_array().is_some_and(|states| !states.is_empty());
    known("hilo:10") && known("hilo:11")
}

const ACCOUNT: &str = "extensions/hilo/account";

/// Ouvre la page de Hilo et rend l'adresse de la dernière page.
async fn signed_in(url: &str, cookie: &str) -> String {
    let response = exchange(url, "POST", ACCOUNT, cookie, b"null").await;
    let page: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    let page = page["url"].as_str().unwrap();
    assert!(page.contains("/oauth2/v2.0/authorize?"), "{page}");
    let asked = query(page);
    format!("{}?code=le%20code%2F1&state={}", asked["redirect_uri"], asked["state"])
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_hilo_account_is_linked_and_driven() {
    let folder = Folder::new("hilo");
    let service = serve().await;
    let port = service.lock().unwrap().port;
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    assert_eq!(http(&url, "POST", ACCOUNT, &cookie, &Value::Null).await.0, 404);
    install(&url, &cookie, &program(port)).await;
    let account = async |url: &str| read(url, "extensions", &cookie).await[0]["account"].clone();
    assert_eq!(account(&url).await, "missing");
    assert!(service.lock().unwrap().asked.is_empty());

    // Seule l'adresse de la dernière page relie le compte.
    assert_eq!(http(&url, "POST", ACCOUNT, "", &Value::Null).await.0, 401);
    let address = signed_in(&url, &cookie).await;
    let wrong = json!({"address": "https://my.home-assistant.io/redirect/oauth"});
    assert_eq!(http(&url, "PUT", ACCOUNT, &cookie, &wrong).await.0, 422);
    assert_eq!(http(&url, "PUT", ACCOUNT, "", &json!({"address": address})).await.0, 401);
    let linked = http(&url, "PUT", ACCOUNT, &cookie, &json!({"address": address})).await;
    assert_eq!(linked.0, 204, "{}", linked.1);
    assert_eq!(account(&url).await, "linked");
    let home = state(&url, &cookie, ready).await;
    assert_eq!(devices(&home), ["hilo:10", "hilo:11"]);

    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, "hilo:10", "set_target_temperature", json!(225)).await;
    run(&mut screen, "hilo:11", "set_power", json!(true)).await;
    {
        let mut service = service.lock().unwrap();
        assert_eq!((service.target, service.on), (22.5, true));
        // Le jeton finit plus tôt que prévu : le suivant le remplace.
        service.early = true;
    }
    run(&mut screen, "hilo:11", "set_brightness", json!(70)).await;

    // Après un redémarrage, la personne n'a rien à refaire.
    drop(server);
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, ready).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, "hilo:10", "set_target_temperature", json!(190)).await;
    assert_eq!(account(&url).await, "linked");
    assert!(service.lock().unwrap().given >= 3);

    // Hilo ne veut plus du compte : les appareils restent, sans répondre.
    service.lock().unwrap().revoked = true;
    let request = json!({"device": "hilo:11", "command": "set_power", "value": false});
    screen.send(Message::text(request.to_string())).await.unwrap();
    let away = |message: &Value| message["unavailable"].as_array().is_some_and(|all| all.len() == 2);
    let home = state(&url, &cookie, away).await;
    assert_eq!(devices(&home), ["hilo:10", "hilo:11"]);
    assert_eq!(account(&url).await, "expired");

    service.lock().unwrap().revoked = false;
    let address = signed_in(&url, &cookie).await;
    assert_eq!(http(&url, "PUT", ACCOUNT, &cookie, &json!({"address": address})).await.0, 204);
    state(&url, &cookie, |message| ready(message) && !away(message)).await;

    // Oublié, le compte emporte ses appareils.
    assert_eq!(http(&url, "DELETE", ACCOUNT, &cookie, &Value::Null).await.0, 204);
    state(&url, &cookie, |message| devices(message).is_empty()).await;
    assert_eq!(account(&url).await, "missing");
}
