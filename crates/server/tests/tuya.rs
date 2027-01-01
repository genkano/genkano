//! Le programme réel, l'extension Tuya et un service Tuya simulé : code QR, demandes
//! chiffrées, appareils et messages MQTT.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::Query;
use axum::http::Uri;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::SinkExt;
use md5::{Digest, Md5};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use rumqttc::{AsyncClient, MqttOptions, QoS};
use serde_json::{Value, json};
use support::{
    Folder, Socket, built_simulated, exchange, free_port, http, install, open, read, start_broker, start_server_with,
    wait_for,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const USER_CODE: &str = "AbC1234";
const BLUE: &str = r#"{"h":240,"s":1000,"v":800}"#;

/// Ce que sait le service.
struct Service {
    port: u16,
    /// Où le courtier parle en TLS, et qui le garantit.
    broker: u16,
    authority: String,
    /// Le nombre de sessions données. Seule la dernière est bonne.
    given: u32,
    /// La personne a balayé le code.
    scanned: bool,
    /// Le service ne veut plus de ce compte.
    revoked: bool,
    /// La prochaine demande est refusée : la session est déjà finie.
    early: bool,
    plug: bool,
    bulb: BTreeMap<String, Value>,
    asked: Vec<String>,
    news: AsyncClient,
}

type Shared = Arc<Mutex<Service>>;

fn query(url: &str) -> BTreeMap<String, String> {
    Query::try_from_uri(&url.parse::<Uri>().unwrap()).unwrap().0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn signed(key: &str, text: &str) -> String {
    hex(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), text.as_bytes()).as_ref())
}

/// Ce qui ouvre une demande et ferme sa réponse.
struct Seal {
    sign: String,
    key: LessSafeKey,
}

impl Seal {
    fn new(request: &str, refresh: &str) -> Self {
        let sign = hex(&Md5::digest(format!("{request}{refresh}")));
        let secret = signed(request, &sign)[..16].to_owned();
        Self { sign, key: LessSafeKey::new(UnboundKey::new(&AES_128_GCM, secret.as_bytes()).unwrap()) }
    }

    fn opened(&self, sealed: &str) -> Value {
        if sealed.is_empty() {
            return Value::Null;
        }
        let mut bytes = STANDARD.decode(sealed).unwrap();
        let (nonce, text) = bytes.split_at_mut(12);
        let nonce = Nonce::try_assume_unique_for_key(nonce).unwrap();
        serde_json::from_slice(self.key.open_in_place(nonce, Aad::empty(), text).unwrap()).unwrap()
    }

    fn sealed(&self, text: &Value) -> String {
        let mut bytes = text.to_string().into_bytes();
        let nonce = Nonce::assume_unique_for_key([7; 12]);
        self.key.seal_in_place_append_tag(nonce, Aad::empty(), &mut bytes).unwrap();
        STANDARD.encode([&[7; 12][..], &bytes].concat())
    }
}

/// Chiffre ce qui va au courtier. Rend le port et le certificat.
async fn encrypt(broker: u16) -> (u16, Vec<u8>) {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let key = rustls_pki_types::PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
    #[expect(deprecated, reason = "le même choix que le programme")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                // Le serveur arrêté coupe parfois en pleine poignée de main.
                let Ok(mut outside) = acceptor.accept(stream).await else { return };
                let mut inside = TcpStream::connect(("127.0.0.1", broker)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut outside, &mut inside).await;
            });
        }
    });
    (port, made.cert.der().to_vec())
}

async fn serve(broker: u16) -> Shared {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let (news, mut events) = AsyncClient::new(MqttOptions::new("tuya", "127.0.0.1", broker), 16);
    tokio::spawn(async move { while events.poll().await.is_ok() {} });
    let (broker, authority) = encrypt(broker).await;
    let service = Arc::new(Mutex::new(Service {
        port: listener.local_addr().unwrap().port(),
        broker,
        authority: STANDARD.encode(authority),
        given: 0,
        scanned: false,
        revoked: false,
        early: false,
        plug: false,
        bulb: [
            ("switch_led", json!(true)),
            ("work_mode", json!("white")),
            ("bright_value_v2", json!(1000)),
            ("temp_value_v2", json!(0)),
            ("colour_data_v2", json!(BLUE)),
        ]
        .map(|(code, value)| (code.to_owned(), value))
        .into(),
        asked: Vec::new(),
        news,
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
        let answer = service.lock().unwrap().answer(line, &headers, &body).to_string();
        let answer = format!("HTTP/1.1 200 X\r\ncontent-length: {}\r\n\r\n{answer}", answer.len());
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
    }
}

impl Service {
    fn answer(&mut self, line: &str, headers: &BTreeMap<&str, &str>, body: &str) -> Value {
        let (method, url) = line.trim_end_matches(" HTTP/1.1").split_once(' ').unwrap();
        let (path, asked) = (url.split('?').next().unwrap(), query(url));
        if let Some(rest) = path.strip_prefix("/v1.0/m/life/home-assistant/qrcode/tokens") {
            assert_eq!(asked["clientid"], "HA_3y9q4ak7g4ephrvke");
            return match (method, rest) {
                ("POST", "") if asked["usercode"] != USER_CODE => {
                    json!({"success": false, "code": "USERCODE_INCORRECT", "msg": "User Code Incorrect"})
                }
                ("POST", "") => json!({"success": true, "result": {"qrcode": "qr-1"}, "t": 1}),
                ("GET", "/qr-1") if !self.scanned => json!({"success": false, "code": "WAIT", "msg": "", "t": 1}),
                ("GET", "/qr-1") => {
                    self.given += 1;
                    let given = self.given;
                    json!({"success": true, "t": 1, "result": {
                        "access_token": format!("jeton{given}"), "refresh_token": format!("durable{given}"),
                        "expire_time": 7200, "uid": "u", "endpoint": format!("http://127.0.0.1:{}", self.port)}})
                }
                other => panic!("demande inconnue : {other:?}"),
            };
        }
        // Le reste va à la région du compte, signé et chiffré.
        let (refresh, access) = (format!("durable{}", self.given), format!("jeton{}", self.given));
        let request = headers["x-requestid"];
        let seal = Seal::new(request, &refresh);
        let sealed_query = asked.get("encdata").map(String::as_str).unwrap_or_default();
        let sealed_body: Value = serde_json::from_str(body).unwrap_or_default();
        let sealed_body = sealed_body["encdata"].as_str().unwrap_or_default();
        let list =
            [("X-appKey", "x-appkey"), ("X-requestId", "x-requestid"), ("X-time", "x-time"), ("X-token", "x-token")];
        let list = list.map(|(name, key)| format!("{name}={}", headers[key])).join("||");
        let good = signed(&seal.sign, &format!("{list}{sealed_query}{sealed_body}")) == headers["x-sign"];
        if !good || self.revoked || std::mem::take(&mut self.early) {
            return json!({"success": false, "code": 1004, "msg": "sign invalid", "t": 1});
        }
        assert_eq!(headers["x-token"], access);
        let (asked, body) = (seal.opened(sealed_query), seal.opened(sealed_body));
        self.asked.push(format!("{method} {path}"));
        json!({"success": true, "t": 1, "result": seal.sealed(&self.result(path, &asked, &body))})
    }

    fn statuses(&self, device: &str) -> Value {
        let list = |(code, value): (&String, &Value)| json!({"code": code, "value": value});
        if device == "plug1" {
            json!([{"code": "switch_1", "value": self.plug}, {"code": "cur_power", "value": 125}])
        } else {
            self.bulb.iter().map(list).collect()
        }
    }

    fn result(&mut self, path: &str, asked: &Value, body: &Value) -> Value {
        let spec =
            |code: &str, kind: &str, values: Value| json!({"code": code, "type": kind, "values": values.to_string()});
        let number = |min: i64, max: i64, scale: u32, unit: &str| json!({"min": min, "max": max, "scale": scale, "step": 1, "unit": unit});
        if let Some(token) = path.strip_prefix("/v1.0/m/token/") {
            assert_eq!(token, format!("durable{}", self.given));
            self.given += 1;
            let given = self.given;
            return json!({"accessToken": format!("jeton{given}"), "refreshToken": format!("durable{given}"),
                "expireTime": 7200, "uid": "u"});
        }
        match path {
            "/v1.0/m/life/users/homes" => json!([{"ownerId": "77", "name": "Maison"}]),
            "/v1.0/m/life/ha/home/devices" => {
                assert_eq!(*asked, json!({"homeId": "77"}));
                json!([
                    {"id": "plug1", "name": "Cafetière", "category": "cz", "product_id": "p1", "online": true,
                        "local_key": "secret", "status": self.statuses("plug1")},
                    {"id": "bulb1", "name": "Lampe", "category": "dj", "product_id": "p2", "online": true,
                        "local_key": "secret", "status": self.statuses("bulb1")},
                ])
            }
            "/v1.1/m/life/plug1/specifications" => {
                let switch = spec("switch_1", "Boolean", json!({}));
                json!({"functions": [switch], "status": [switch, spec("cur_power", "Integer", number(0, 50_000, 1, "W"))]})
            }
            "/v1.1/m/life/bulb1/specifications" => {
                let all = [
                    spec("switch_led", "Boolean", json!({})),
                    spec("work_mode", "Enum", json!({"range": ["white", "colour", "scene", "music"]})),
                    spec("bright_value_v2", "Integer", number(10, 1000, 0, "")),
                    spec("temp_value_v2", "Integer", number(0, 1000, 0, "")),
                    spec(
                        "colour_data_v2",
                        "Json",
                        json!({"h": {"min": 0, "max": 360}, "s": {"min": 0, "max": 1000},
                        "v": {"min": 0, "max": 1000}}),
                    ),
                ];
                json!({"functions": all, "status": all})
            }
            // La prise annonce ses changements par numéros, et l'ampoule par noms.
            "/v1.0/m/life/devices/plug1/status" => {
                let point = |id: u64, code: &str| {
                    json!({"dpId": id, "statusCode": code, "statusFormat": format!("{{\"{code}\":\"$\"}}"),
                        "valueConvert": "default", "supportLocal": true, "enumMappingMap": {}})
                };
                json!({"productKey": "k", "dpStatusRelationDTOS": [point(1, "switch_1"), point(19, "cur_power")]})
            }
            "/v1.0/m/life/devices/bulb1/status" => json!({"productKey": "k", "dpStatusRelationDTOS": [
                {"dpId": 20, "statusCode": "switch_led", "supportLocal": false}]}),
            "/v1.0/m/life/ha/plug1/code/custom-type" => json!(false),
            "/v1.0/m/life/ha/access/config" => {
                assert!(body["linkId"].as_str().unwrap().starts_with("genkano."));
                json!({"url": format!("ssl://127.0.0.1:{}", self.broker), "authority": self.authority, "clientId": body["linkId"],
                    "username": "moi", "password": "mot", "expireTime": 7200,
                    "topic": {"ownerId": {"sub": "owner/{ownerId}/out"}, "devId": {"sub": "device/{devId}/out"}}})
            }
            "/v1.0/m/life/ha/devices/detail" => {
                let all = asked["devIds"].as_str().unwrap().split(',');
                all.map(|id| json!({"id": id, "status": self.statuses(id)})).collect()
            }
            "/v1.1/m/thing/plug1/commands" => {
                assert_eq!(body["commands"][0]["code"], "switch_1");
                self.plug = body["commands"][0]["value"].as_bool().unwrap();
                self.tell("device/plug1/out/pen", "plug1", json!([{"dpId": 1, "t": 1, "value": self.plug}]));
                json!(true)
            }
            "/v1.1/m/thing/bulb1/commands" => {
                let all = body["commands"].as_array().unwrap();
                for one in all {
                    let known = self.bulb.insert(one["code"].as_str().unwrap().into(), one["value"].clone());
                    assert!(known.is_some(), "{one}");
                }
                self.tell("device/bulb1/out/sta", "bulb1", json!(all));
                json!(true)
            }
            _ => panic!("demande inconnue : {path} {asked} {body}"),
        }
    }

    fn tell(&self, topic: &str, device: &str, status: Value) {
        let message = json!({"protocol": 4, "data": {"devId": device, "status": status}, "t": 1}).to_string();
        self.news.try_publish(topic, QoS::AtLeastOnce, false, message).unwrap();
    }
}

/// L'extension, dont les adresses mènent au service simulé. Un programme compilé ne
/// change pas de longueur : des zéros comblent la différence.
fn program(port: u16, broker: u16) -> Vec<u8> {
    let mut program = built_simulated("extensions/tuya", "tuya");
    for (from, scheme, port) in
        [("https://apigw.iotbing.com", "http://", port), ("tls://*.tuyaus.com:8883", "tls://", broker)]
    {
        let end = format!("177.0.0.1:{port}");
        let to = format!("{scheme}{}{end}", "0".repeat(from.len() - scheme.len() - end.len()));
        let mut found = 0;
        while let Some(at) = program.windows(from.len()).position(|part| part == from.as_bytes()) {
            program[at..at + to.len()].copy_from_slice(to.as_bytes());
            found += 1;
        }
        assert!(found > 0);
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

fn ready(message: &Value) -> bool {
    let known = |id: &str| message["states"][id].as_array().is_some_and(|states| !states.is_empty());
    known("tuya:plug1") && known("tuya:bulb1") && !away(message)
}

fn away(message: &Value) -> bool {
    message["unavailable"].as_array().is_some_and(|all| all.len() == 2)
}

const ACCOUNT: &str = "extensions/tuya/account";

/// Demande un code QR.
async fn shown(url: &str, cookie: &str) {
    let asked = json!({"fields": {"user_code": format!(" {USER_CODE} ")}}).to_string();
    let response = exchange(url, "POST", ACCOUNT, cookie, asked.as_bytes()).await;
    let code: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(code["way"], "scan");
    assert!(code["size"].as_u64().unwrap() > 20 && code["path"].as_str().unwrap().starts_with('M'));
}

/// Demande des nouvelles jusqu'à ce que le compte soit relié.
async fn linked(url: &str, cookie: &str) {
    timeout(Duration::from_secs(30), async {
        loop {
            match http(url, "PUT", ACCOUNT, cookie, &json!({"waiting": true})).await.0 {
                202 => tokio::time::sleep(Duration::from_millis(200)).await,
                status => return assert_eq!(status, 204),
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2 et Mosquitto"]
async fn a_tuya_account_is_linked_and_driven() {
    let folder = Folder::new("tuya");
    let broker = free_port();
    let _broker = start_broker(broker, &folder).await;
    let service = serve(broker).await;
    let (port, encrypted) = {
        let service = service.lock().unwrap();
        (service.port, service.broker)
    };
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &program(port, encrypted)).await;
    let account = async |url: &str| read(url, "extensions", &cookie).await[0]["account"].clone();
    assert_eq!(account(&url).await, "missing");

    // Le compte ne se relie qu'une fois le code balayé.
    let fields = |code: &str| json!({"fields": {"user_code": code}});
    assert_eq!(http(&url, "POST", ACCOUNT, "", &fields(USER_CODE)).await.0, 401);
    for wrong in [fields("autre"), fields("a&b"), fields(" "), json!({"fields": {}}), json!(7), Value::Null] {
        assert_eq!(http(&url, "POST", ACCOUNT, &cookie, &wrong).await.0, 422, "{wrong}");
    }
    let waiting = json!({"waiting": true});
    assert_eq!(http(&url, "PUT", ACCOUNT, &cookie, &waiting).await.0, 404);
    shown(&url, &cookie).await;
    assert_eq!(http(&url, "PUT", ACCOUNT, "", &waiting).await.0, 401);
    assert_eq!(http(&url, "PUT", ACCOUNT, &cookie, &waiting).await.0, 202);
    // La personne renonce : le code balayé ensuite ne relie rien.
    let linking = format!("{ACCOUNT}/linking");
    assert_eq!(http(&url, "DELETE", &linking, "", &Value::Null).await.0, 401);
    assert_eq!(http(&url, "DELETE", &linking, &cookie, &Value::Null).await.0, 204);
    assert_eq!(http(&url, "PUT", ACCOUNT, &cookie, &waiting).await.0, 404);
    service.lock().unwrap().scanned = true;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(service.lock().unwrap().given, 0);
    assert_eq!(account(&url).await, "missing");

    shown(&url, &cookie).await;
    linked(&url, &cookie).await;
    assert_eq!(account(&url).await, "linked");
    let home = state(&url, &cookie, ready).await;
    assert_eq!(devices(&home), ["tuya:bulb1", "tuya:plug1"]);

    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, "tuya:plug1", "set_power", json!(true)).await;
    assert!(service.lock().unwrap().plug);
    run(&mut screen, "tuya:bulb1", "set_color", json!({"hue": 120, "saturation": 50})).await;
    assert_eq!(service.lock().unwrap().bulb["colour_data_v2"], r#"{"h":120,"s":500,"v":1000}"#);
    run(&mut screen, "tuya:bulb1", "set_brightness", json!(40)).await;
    assert_eq!(service.lock().unwrap().bulb["colour_data_v2"], r#"{"h":120,"s":500,"v":400}"#);
    run(&mut screen, "tuya:bulb1", "set_color_temperature", json!(153)).await;
    {
        let mut service = service.lock().unwrap();
        assert_eq!((&service.bulb["work_mode"], &service.bulb["temp_value_v2"]), (&json!("white"), &json!(1000)));
        // La session finit plus tôt que prévu : la suivante la remplace.
        service.early = true;
    }
    run(&mut screen, "tuya:plug1", "set_power", json!(false)).await;
    assert_eq!(service.lock().unwrap().given, 2);

    // Un changement fait dans l'application arrive tout seul. L'abonnement a pu
    // prendre un moment.
    timeout(Duration::from_secs(20), async {
        loop {
            {
                let mut service = service.lock().unwrap();
                service.plug = true;
                service.tell("device/plug1/out/pen", "plug1", json!([{"dpId": 1, "t": 1, "value": true}]));
            }
            let snapshot = state(&url, &cookie, |_| true).await;
            if snapshot["states"]["tuya:plug1"].to_string().contains(r#""power","value":true"#) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap();
    assert!(service.lock().unwrap().asked.iter().filter(|asked| asked.contains("home/devices")).count() <= 3);

    // Après un redémarrage, la personne n'a rien à refaire.
    drop(server);
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, ready).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, "tuya:plug1", "set_power", json!(false)).await;

    // Tuya ne veut plus du compte : les appareils restent, sans répondre.
    service.lock().unwrap().revoked = true;
    let request = json!({"device": "tuya:plug1", "command": "set_power", "value": true});
    screen.send(Message::text(request.to_string())).await.unwrap();
    let home = state(&url, &cookie, away).await;
    assert_eq!(devices(&home).len(), 2);
    assert_eq!(account(&url).await, "expired");

    service.lock().unwrap().revoked = false;
    shown(&url, &cookie).await;
    linked(&url, &cookie).await;
    assert_eq!(account(&url).await, "linked");
    state(&url, &cookie, ready).await;

    // Oublié, le compte emporte ses appareils.
    assert_eq!(http(&url, "DELETE", ACCOUNT, &cookie, &Value::Null).await.0, 204);
    state(&url, &cookie, |message| devices(message).is_empty()).await;
    assert_eq!(account(&url).await, "missing");
}
