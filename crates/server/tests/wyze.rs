//! Le programme réel, l'extension Wyze et un service Wyze simulé : compte relié par un
//! formulaire, prise, et mise en relation avec une caméra.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Folder, Socket, built, http, install, open, read, start_server_with, wait_for};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Error, Message};

/// Ce que sait le service.
struct Service {
    port: u16,
    /// Le nombre de jetons donnés. Seul le dernier est bon.
    given: u32,
    /// Le service ne veut plus de ce compte.
    revoked: bool,
    on: bool,
    camera_on: bool,
    /// Combien de fois la caméra a été réveillée.
    woken: u32,
    asked: Vec<String>,
}

type Shared = Arc<Mutex<Service>>;

async fn serve() -> Shared {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let service = Service { port, given: 0, revoked: false, on: false, camera_on: true, woken: 0, asked: Vec::new() };
    let service = Arc::new(Mutex::new(service));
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
    let mut start = [0; 4];
    while stream.peek(&mut start).await.unwrap_or(4) < start.len() {
        tokio::task::yield_now().await;
    }
    if &start == b"GET " {
        return camera(stream).await;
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
        let length: usize = headers["content-length"].parse().unwrap();
        while request.len() < end + 4 + length {
            assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
        }
        let body: Value = serde_json::from_slice(&request[end + 4..end + 4 + length]).unwrap();
        request.drain(..end + 4 + length);
        let path = line.trim_start_matches("POST ").trim_end_matches(" HTTP/1.1");
        let (status, answer) = service.lock().unwrap().answer(path, &headers, &body);
        let answer = answer.to_string();
        let answer = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\n\r\n{answer}", answer.len());
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
    }
}

impl Service {
    fn tokens(&mut self) -> Value {
        self.given += 1;
        let given = self.given;
        json!({"access_token": format!("jeton-{given}"), "refresh_token": format!("durable-{given}")})
    }

    fn answer(&mut self, path: &str, headers: &BTreeMap<&str, &str>, body: &Value) -> (u16, Value) {
        self.asked.push(format!("{path} {body}"));
        let token = format!("jeton-{}", self.given);
        let good = |data: Value| (200, json!({"code": "1", "data": data}));
        match path {
            "/api/user/login" => {
                // Le mot de passe « secret », résumé trois fois.
                let known = headers["keyid"] == "numero-1" && headers["apikey"] == "cle-1";
                if !known || body["email"] != "alice@maison.example" || body["password"] != PASSWORD {
                    return (400, json!({"errorCode": 1000, "description": "Invalid credentials"}));
                }
                (200, self.tokens())
            }
            "/app/user/refresh_token" => {
                if self.revoked || body["refresh_token"] != format!("durable-{}", self.given) {
                    return (200, json!({"code": "2002", "msg": "refresh token error"}));
                }
                good(self.tokens())
            }
            "/device-management/api/action/run_action" => {
                assert_eq!((headers["authorization"], &body["targetInfo"]["id"]), (&*token, &json!("CAM1")));
                assert_eq!(body["capabilities"][0]["functions"][0]["name"], "wakeup");
                self.woken += 1;
                good(json!({}))
            }
            "/app/v4/camera/get-streams" => {
                assert!(self.woken > 0);
                assert_eq!((headers["access_token"], headers["authorization"]), (&*token, &*token));
                assert_eq!(headers["signature2"].len(), 32);
                let camera = &body["device_list"][0];
                assert_eq!((&camera["device_id"], &camera["provider"]), (&json!("CAM1"), &json!("webrtc")));
                let url = format!("ws://127.0.0.1:{}/?X-Amz-Signature=a%252Fb", self.port);
                let servers = json!([{"url": "turn:a.example:443", "username": "u", "credential": "c"}]);
                good(json!([{
                    "property": {"iot-device::iot-state": i32::from(self.camera_on), "iot-device::iot-power": 0},
                    "params": {"signaling_url": url, "ice_servers": servers, "auth_token": ""},
                }]))
            }
            _ if self.revoked || body["access_token"] != token => (200, json!({"code": "2001", "msg": "token"})),
            "/app/v2/home_page/get_object_list" => good(json!({"device_list": [
                {"mac": "PLUG", "product_model": "WLPPO", "product_type": "OutdoorPlug", "nickname": "Dehors"},
                {"mac": "PLUG-0001", "product_model": "WLPPO-SUB", "product_type": "OutdoorPlug",
                    "nickname": "Guirlande"},
                {"mac": "CAM1", "product_model": "AN_RSCW", "product_type": "Camera", "nickname": "Entrée"},
            ]})),
            "/app/v2/device/get_property_list" => {
                let on = if self.on { "1" } else { "0" };
                good(json!({"property_list": [{"pid": "P3", "value": on}, {"pid": "P5", "value": "1"}]}))
            }
            "/app/v2/device/set_property" => {
                assert_eq!((&body["device_mac"], &body["pid"]), (&json!("PLUG-0001"), &json!("P3")));
                self.on = body["pvalue"] == "1";
                good(json!({}))
            }
            _ => panic!("demande inconnue : {path}"),
        }
    }
}

const PASSWORD: &str = "19ff59e135cce19e3493402cb3884628";

/// La caméra, qui répond à une offre comme à travers Amazon Kinesis.
async fn camera(stream: TcpStream) {
    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
    // Elle se réveille, et manque la première offre.
    let mut asleep = true;
    while let Some(Ok(message)) = socket.next().await {
        // Un ping n'a pas d'autre réponse que celle de la connexion.
        let Message::Text(text) = message else { continue };
        if std::mem::take(&mut asleep) {
            continue;
        }
        let heard: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(heard["recipientClientId"], "MASTER");
        let payload = BASE64_STANDARD.decode(heard["messagePayload"].as_str().unwrap()).unwrap();
        let payload: Value = serde_json::from_slice(&payload).unwrap();
        let (kind, answer) = match heard["action"].as_str().unwrap() {
            "SDP_OFFER" => ("SDP_ANSWER", json!({"type": "answer", "sdp": format!("à {}", payload["sdp"])})),
            _ => ("ICE_CANDIDATE", json!({"candidate": "chemin", "sdpMid": "0", "sdpMLineIndex": 0})),
        };
        let payload = BASE64_STANDARD.encode(answer.to_string());
        let message = json!({"messageType": kind, "messagePayload": payload});
        socket.send(Message::text(message.to_string())).await.unwrap();
    }
}

/// L'extension, dont les adresses mènent au service simulé. Un programme compilé ne
/// change pas de longueur : des zéros comblent la différence.
fn program(port: u16) -> Vec<u8> {
    let mut program = built("extensions/wyze", "wyze");
    for host in [
        "app.wyzecam.com",
        "auth-prod.api.wyze.com",
        "devicemgmt-service-beta.wyze.com",
        "kinesisvideo.us-west-2.amazonaws.com",
    ] {
        let from = format!("https://{host}");
        let end = format!("177.0.0.1:{port}");
        let to = format!("http://{}{end}", "0".repeat(from.len() - 7 - end.len()));
        let mut found = 0;
        while let Some(at) = program.windows(from.len()).position(|part| part == from.as_bytes()) {
            program[at..at + to.len()].copy_from_slice(to.as_bytes());
            found += 1;
        }
        assert!(found > 0, "{host}");
    }
    program
}

async fn run(screen: &mut Socket, on: bool) -> Value {
    let request = json!({"device": "wyze:PLUG-0001", "command": "set_power", "value": on});
    screen.send(Message::text(request.to_string())).await.unwrap();
    let end = wait_for(screen, |message| {
        let status = &message["event"]["data"]["status"]["status"];
        status == "confirmed" || status == "failed"
    });
    end.await["event"]["data"]["status"].clone()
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

/// Veut voir un appareil, et rend la connexion ou le statut du refus.
async fn watch(url: &str, cookie: &str, device: &str) -> Result<Socket, u16> {
    let url = url.replace("/api/v1/live", &format!("/api/v1/devices/{device}/live"));
    open(&url, cookie).await.map_err(|error| match error {
        Error::Http(response) => response.status().as_u16(),
        error => panic!("{error}"),
    })
}

const ACCOUNT: &str = "extensions/wyze/account";

fn written(password: &str) -> Value {
    json!({"fields": {"email": "alice@maison.example", "password": password, "key_id": "numero-1", "api_key": "cle-1"}})
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_wyze_account_shows_its_plug_and_its_camera() {
    let folder = Folder::new("wyze");
    let service = serve().await;
    let port = service.lock().unwrap().port;
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &program(port)).await;
    let account = async |url: &str| read(url, "extensions", &cookie).await[0]["account"].clone();
    assert_eq!(account(&url).await, "missing");
    assert!(service.lock().unwrap().asked.is_empty());

    assert_eq!(http(&url, "PUT", ACCOUNT, "", &written("secret")).await.0, 401);
    assert_ne!(http(&url, "PUT", ACCOUNT, &cookie, &written("faux")).await.0, 204);
    // Ce compte n'a pas de page à ouvrir.
    assert_eq!(http(&url, "POST", ACCOUNT, &cookie, &Value::Null).await.0, 404);
    let linked = http(&url, "PUT", ACCOUNT, &cookie, &written("secret")).await;
    assert_eq!(linked.0, 204, "{}", linked.1);
    assert_eq!(account(&url).await, "linked");
    let ready = |message: &Value| message["states"]["wyze:PLUG-0001"][0]["value"] == false;
    let home = state(&url, &cookie, ready).await;
    assert_eq!(home["cameras"], json!(["wyze:CAM1"]));
    assert_eq!(home["home"]["devices"].as_array().unwrap().len(), 2);
    let mut screen = open(&url, &cookie).await.unwrap();
    assert_eq!(run(&mut screen, true).await["status"], "confirmed");
    assert!(service.lock().unwrap().on);

    // Une personne de la maison voit la caméra, et personne d'autre.
    assert_eq!(watch(&url, "", "wyze:CAM1").await.unwrap_err(), 401);
    assert_eq!(watch(&url, &cookie, "wyze:PLUG-0001").await.unwrap_err(), 404);
    let mut picture = watch(&url, &cookie, "wyze:CAM1").await.unwrap();
    let told = wait_for(&mut picture, |_| true).await;
    let servers = json!([{"urls": "turn:a.example:443", "username": "u", "credential": "c"}]);
    assert_eq!(told, json!({"type": "ready", "ice_servers": servers}));
    picture.send(Message::text(json!({"type": "offer", "sdp": "offre"}).to_string())).await.unwrap();
    let told = wait_for(&mut picture, |_| true).await;
    assert_eq!(told, json!({"type": "answer", "sdp": "à \"offre\""}));
    let path = json!({"type": "candidate", "candidate": {"candidate": "a", "sdpMid": "0", "sdpMLineIndex": 0}});
    picture.send(Message::text(path.to_string())).await.unwrap();
    let told = wait_for(&mut picture, |_| true).await;
    assert_eq!(told["candidate"]["candidate"], "chemin");
    drop(picture);
    service.lock().unwrap().camera_on = false;
    let mut picture = watch(&url, &cookie, "wyze:CAM1").await.unwrap();
    let told = wait_for(&mut picture, |_| true).await;
    let reason = "la caméra est hors ligne";
    assert_eq!(told, json!({"type": "failed", "reason": reason}));

    // Après un redémarrage, le jeton durable suffit, et le mot de passe n'est nulle part.
    drop(server);
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, |message| message["states"]["wyze:PLUG-0001"][0]["value"] == true).await;
    assert_eq!(account(&url).await, "linked");
    // Un jeton à la connexion, puis un seul à chaque départ de l'extension.
    let renewed = |one: &&String| one.starts_with("/app/user/refresh_token");
    let renewed = service.lock().unwrap().asked.iter().filter(renewed).count();
    assert_eq!((service.lock().unwrap().given, renewed), (3, 2));
    let kept = std::fs::read(folder.0.join("maison.db")).unwrap();
    for secret in [PASSWORD, "cle-1", "alice@maison.example"] {
        assert!(!kept.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret}");
    }

    // Wyze ne veut plus du compte : les appareils restent, sans répondre.
    service.lock().unwrap().revoked = true;
    let mut screen = open(&url, &cookie).await.unwrap();
    assert_eq!(run(&mut screen, false).await["status"], "failed");
    let away = |message: &Value| message["unavailable"].as_array().is_some_and(|all| all.len() == 2);
    state(&url, &cookie, away).await;
    assert_eq!(account(&url).await, "expired");
}
