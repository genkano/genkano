//! Le programme réel, les extensions Google Cast, Android TV, Samsung TV et Apple TV, et des
//! appareils simulés qui parlent par de vraies connexions.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use genkano_apple_tv::simulated::Apple;
use genkano_extension::PeerIdentity;
use genkano_link::wire::{Writer, fields, put_varint, varint};
use mdns_sd::{ServiceDaemon, ServiceInfo};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme};
use serde_json::{Value, json};
use support::{Folder, Socket, built, http, install, open, read, start_server_with, wait_for};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Un téléviseur demande un certificat sans connaître celui qui viendra.
#[derive(Debug)]
struct Anyone(CryptoProvider);

impl ClientCertVerifier for Anyone {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, certificate, signature, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signature, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[expect(deprecated, reason = "le même chiffrement que Genkano")]
fn cryptography() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Écoute sur ce port avec ce certificat.
async fn listen(port: u16, own: &PeerIdentity, asks: bool) -> (TcpListener, TlsAcceptor) {
    let provider = cryptography();
    let builder = ServerConfig::builder_with_provider(Arc::new(provider.clone()));
    let builder = builder.with_safe_default_protocol_versions().unwrap();
    let builder = if asks {
        builder.with_client_cert_verifier(Arc::new(Anyone(provider)))
    } else {
        builder.with_no_client_auth()
    };
    let key = PrivatePkcs8KeyDer::from(own.key.clone()).into();
    let config = builder.with_single_cert(vec![own.certificate.clone().into()], key).unwrap();
    (TcpListener::bind(("127.0.0.1", port)).await.unwrap(), TlsAcceptor::from(Arc::new(config)))
}

/// Le module et l'exposant de la clé d'un certificat, tels qu'ils y sont écrits.
fn numbers(certificate: &[u8]) -> Vec<u8> {
    let start = [0x02, 0x82, 0x01, 0x01, 0x00];
    let at = certificate.windows(5).position(|part| part == start).unwrap() + 5;
    let end = [0x02, 0x03, 0x01, 0x00, 0x01];
    assert_eq!(certificate[at + 256..at + 261], end);
    [&certificate[at..at + 256], &[1, 0, 1]].concat()
}

/// Un message précédé de sa longueur, ou `None` à la fin de la connexion.
async fn next(stream: &mut TlsStream<TcpStream>, received: &mut Vec<u8>) -> Option<Vec<u8>> {
    loop {
        if let Some((length, rest)) = varint(received)
            && let Some(message) = rest.get(..length as usize)
        {
            let message = message.to_vec();
            received.drain(..received.len() - rest.len() + message.len());
            return Some(message);
        }
        if !matches!(stream.read_buf(received).await, Ok(1..)) {
            return None;
        }
    }
}

async fn say(stream: &mut TlsStream<TcpStream>, message: Vec<u8>) {
    let mut bytes = Vec::new();
    put_varint(&mut bytes, message.len() as u64);
    bytes.extend(message);
    let _ = stream.write_all(&bytes).await;
}

/// Un téléviseur Android : le code qu'il affiche, et ce qu'il a retenu.
struct Television {
    code: watch::Receiver<String>,
    trusted: Arc<watch::Sender<Option<Vec<u8>>>>,
}

impl Television {
    async fn start() -> Self {
        let own = PeerIdentity::create().unwrap();
        let (shown, code) = watch::channel(String::new());
        let trusted = Arc::new(watch::Sender::new(None));
        let pairing = listen(6467, &own, true).await;
        tokio::spawn(pair(pairing, own.certificate.clone(), shown, Arc::clone(&trusted)));
        tokio::spawn(remote(listen(6466, &own, true).await, Arc::clone(&trusted)));
        Self { code, trusted }
    }
}

async fn pair(
    (listener, acceptor): (TcpListener, TlsAcceptor),
    own: Vec<u8>,
    shown: watch::Sender<String>,
    trusted: Arc<watch::Sender<Option<Vec<u8>>>>,
) {
    let mut turn: u8 = 0;
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        // Une simple vérification de l'adresse ne va pas plus loin.
        let Ok(mut stream) = acceptor.accept(stream).await else { continue };
        let client = stream.get_ref().1.peer_certificates().unwrap()[0].to_vec();
        turn += 1;
        let digits = [0xa0, turn];
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        [&numbers(&client), &numbers(&own), &digits[..]].into_iter().for_each(|part| hash.update(part));
        let secret = hash.finish();
        let mut received = Vec::new();
        while let Some(message) = next(&mut stream, &mut received).await {
            let read = fields(&message).unwrap();
            assert_eq!((read[0].1.number(), read[1].1.number()), (2, 200));
            let (kind, content) = (read[2].0, read[2].1.bytes());
            let answer = |field| Writer::default().number(1, 2_u32).number(2, 200_u32).bytes(field, &[]).done();
            match kind {
                10 => say(&mut stream, answer(11)).await,
                20 => say(&mut stream, answer(20)).await,
                30 => {
                    shown.send_replace(format!("{:02X}A0{turn:02X}", secret.as_ref()[0]));
                    say(&mut stream, answer(31)).await;
                }
                // Un ancien code : le téléviseur refuse, et en montrera un autre.
                40 if fields(content).unwrap()[0].1.bytes() != secret.as_ref() => {
                    say(&mut stream, Writer::default().number(1, 2_u32).number(2, 402_u32).done()).await;
                    break;
                }
                40 => {
                    trusted.send_replace(Some(client.clone()));
                    say(&mut stream, answer(41)).await;
                }
                _ => panic!("message {kind}"),
            }
        }
    }
}

async fn remote((listener, acceptor): (TcpListener, TlsAcceptor), trusted: Arc<watch::Sender<Option<Vec<u8>>>>) {
    let (mut on, mut level) = (false, 8_u32);
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let Ok(mut stream) = acceptor.accept(stream).await else { continue };
        let client = stream.get_ref().1.peer_certificates().unwrap()[0].to_vec();
        if trusted.borrow().as_ref() != Some(&client) {
            continue;
        }
        let info = Writer::default().text(1, "BRAVIA 4K").text(2, "Sony").done();
        let hello = Writer::default().number(1, 615_u32).bytes(2, &info).done();
        say(&mut stream, Writer::default().bytes(1, &hello).done()).await;
        let mut received = Vec::new();
        let mut watching = trusted.subscribe();
        loop {
            let message = tokio::select! {
                message = next(&mut stream, &mut received) => message,
                _ = watching.changed() => None,
            };
            let Some(message) = message else { break };
            let started = || Writer::default().bytes(40, &Writer::default().number(1, on).done()).done();
            let sound = |level: u32| {
                let volume = Writer::default().number(6, 40_u32).number(7, level).done();
                Writer::default().bytes(50, &volume).done()
            };
            let read = fields(&message).unwrap();
            match read[0].0 {
                1 => say(&mut stream, Writer::default().bytes(2, &[8, 1]).done()).await,
                2 => {
                    say(&mut stream, started()).await;
                    say(&mut stream, sound(level)).await;
                }
                10 => match fields(read[0].1.bytes()).unwrap()[0].1.number() {
                    26 => {
                        on = !on;
                        say(&mut stream, Writer::default().bytes(40, &[8, on.into()]).done()).await;
                    }
                    key @ (24 | 25) => {
                        level = if key == 24 { level + 1 } else { level - 1 };
                        say(&mut stream, sound(level)).await;
                    }
                    key => panic!("touche {key}"),
                },
                kind => panic!("message {kind}"),
            }
        }
    }
}

/// Un Chromecast qui joue un morceau.
async fn speaker(heard: mpsc::UnboundedSender<String>) {
    let own = PeerIdentity::create().unwrap();
    let (listener, acceptor) = listen(8009, &own, false).await;
    let (mut level, mut playing) = (0.5, true);
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let Ok(mut stream) = acceptor.accept(stream).await else { continue };
        while let Ok(length) = stream.read_u32().await {
            let mut message = vec![0; length as usize];
            stream.read_exact(&mut message).await.unwrap();
            let read = fields(&message).unwrap();
            let text = |wanted| read.iter().find(|(field, _)| *field == wanted).unwrap().1.text();
            let (to, namespace) = (text(3), text(4));
            let content: Value = serde_json::from_str(&text(6)).unwrap();
            let kind = content["type"].as_str().unwrap();
            let _ = heard.send(format!("{to} {kind}"));
            match kind {
                "SET_VOLUME" => level = content["volume"]["level"].as_f64().unwrap(),
                "PLAY" => playing = true,
                "PAUSE" => playing = false,
                _ => {}
            }
            let media = "urn:x-cast:com.google.cast.media";
            let answer = match kind {
                "GET_STATUS" | "SET_VOLUME" if to == "receiver-0" => json!({"type": "RECEIVER_STATUS", "status": {
                    "applications": [{"transportId": "web-5", "displayName": "Musique", "namespaces": [{"name": media}]}],
                    "volume": {"level": level, "muted": false}}}),
                "GET_STATUS" | "PLAY" | "PAUSE" => json!({"type": "MEDIA_STATUS", "status": [{
                    "mediaSessionId": 1, "playerState": if playing { "PLAYING" } else { "PAUSED" },
                    "supportedMediaCommands": 0, "media": {"metadata": {"title": "La mer"}}}]}),
                _ => continue,
            };
            let bytes = Writer::default().required(1, 0_u32).text(2, &to).text(3, "sender-0").text(4, &namespace);
            let bytes = bytes.required(5, 0_u32).text(6, &answer.to_string()).done();
            let _ = stream.write_all(&[&(bytes.len() as u32).to_be_bytes()[..], &bytes].concat()).await;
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

/// L'avancement du premier appareil de cette extension.
fn progress<'a>(message: &'a Value, extension: &str) -> &'a Value {
    let linked = message["linked"].as_array().into_iter().flatten().find(|linked| linked["extension"] == extension);
    linked.map_or(&Value::Null, |linked| &linked["nodes"][0]["progress"])
}

/// Un état envoyé à l'ouverture de la connexion.
async fn state(url: &str, cookie: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    timeout(Duration::from_secs(60), async {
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

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2, et les ports 6466, 6467 et 8009"]
async fn televisions_are_joined_and_driven() {
    let folder = Folder::new("televisions");
    let mut television = Television::start().await;
    let (hear, mut heard) = mpsc::unbounded_channel();
    tokio::spawn(speaker(hear));
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    let own = json!({"host": "127.0.0.1", "name": "Salon"});
    assert_eq!(http(&url, "POST", "extensions/cast/peers", &cookie, &own).await.0, 404);
    install(&url, &cookie, &built("extensions/cast", "cast")).await;
    install(&url, &cookie, &built("extensions/android-tv", "android_tv")).await;

    // Le Chromecast se relie sans code.
    let peers = "extensions/cast/peers";
    assert_eq!(http(&url, "POST", peers, "", &own).await.0, 401);
    assert_eq!(http(&url, "POST", peers, &cookie, &json!({"host": "http://a"})).await.0, 422);
    assert_eq!(http(&url, "POST", peers, &cookie, &json!({"host": "127.0.0.2:1"})).await.0, 502);
    let mut screen = open(&url, &cookie).await.unwrap();
    assert_eq!(http(&url, "POST", peers, &cookie, &own).await.0, 201);
    let home = wait_for(&mut screen, |message| device(message, "Salon").is_some()).await;
    let cast = device(&home, "Salon").unwrap();
    assert!(cast.starts_with("cast:"), "{cast}");
    wait_for(&mut screen, |message| message["cards"][0]["lines"][1]["value"] == "La mer").await;
    run(&mut screen, &cast, "set_playing", json!(false)).await;
    run(&mut screen, &cast, "set_playing", json!(true)).await;
    run(&mut screen, &cast, "set_volume", json!(20)).await;
    let mut said = Vec::new();
    while let Ok(line) = heard.try_recv() {
        said.push(line);
    }
    let expected = [
        "receiver-0 CONNECT",
        "receiver-0 GET_STATUS",
        "web-5 CONNECT",
        "web-5 GET_STATUS",
        "web-5 PAUSE",
        "web-5 PLAY",
        "receiver-0 SET_VOLUME",
    ];
    assert_eq!(said, expected);

    // Le téléviseur attend son code avant de devenir un appareil de la maison.
    let peers = "extensions/android-tv/peers";
    let own = json!({"host": "127.0.0.1", "name": "Télévision"});
    assert_eq!(http(&url, "POST", peers, &cookie, &own).await.0, 201);
    let waiting = state(&url, &cookie, |message| progress(message, "android-tv") == "needs_code").await;
    assert_eq!(device(&waiting, "Télévision"), None);
    let linked = waiting["linked"].as_array().unwrap().iter().find(|one| one["extension"] == "android-tv").unwrap();
    let pairing = format!("{peers}/{}/code", linked["nodes"][0]["address"].as_str().unwrap());
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": "zz"})).await.0, 422);
    assert_eq!(http(&url, "PUT", &pairing, "", &json!({"code": null})).await.0, 401);
    let first = television.code.borrow_and_update().clone();
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": null})).await.0, 204);
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": first})).await.0, 422);
    // Le troisième code remplace celui qui vient d'être refusé.
    let third = television.code.wait_for(|code| code.ends_with("A003"));
    let code = timeout(Duration::from_secs(10), third).await.unwrap().unwrap().clone();
    state(&url, &cookie, |message| progress(message, "android-tv") == "needs_code").await;
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": code.to_lowercase()})).await.0, 204);
    let home = state(&url, &cookie, |message| device(message, "Télévision").is_some()).await;
    let tv = device(&home, "Télévision").unwrap();
    // Sans volume connu, la commande ne pourrait pas aboutir.
    let mut screen = open(&url, &cookie).await.unwrap();
    let ready = |message: &Value| message["states"][&tv].as_array().is_some_and(|states| states.len() == 2);
    state(&url, &cookie, ready).await;
    run(&mut screen, &tv, "set_power", json!(true)).await;
    run(&mut screen, &tv, "set_volume", json!(75)).await;
    run(&mut screen, &tv, "set_volume", json!(10)).await;
    run(&mut screen, &tv, "set_power", json!(false)).await;

    // Après une coupure, aucun code n'est demandé.
    drop(server);
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, ready).await;
    assert!(!television.code.has_changed().unwrap());
    assert_eq!(read(&url, "extensions", &cookie).await[0]["status"], "running");

    // Le téléviseur oublie la maison, qui demande un nouveau code.
    television.trusted.send_replace(None);
    state(&url, &cookie, |message| progress(message, "android-tv") == "needs_code").await;
    let own = pairing.trim_end_matches("/code");
    assert_eq!(http(&url, "DELETE", own, &cookie, &Value::Null).await.0, 204);
    assert_eq!(http(&url, "DELETE", own, &cookie, &Value::Null).await.0, 404);
    assert_eq!(http(&url, "DELETE", "extensions/cast", &cookie, &Value::Null).await.0, 204);
    let left = state(&url, &cookie, |message| message["home"]["devices"] == json!([])).await;
    assert_eq!(
        left["linked"],
        json!([{"extension": "android-tv", "name": "Android TV", "consent": false, "nodes": []}])
    );
}

/// Un téléviseur Samsung, tel que la personne devant lui le voit.
#[derive(Clone)]
struct Samsung {
    /// La personne accepte ce qui s'affiche.
    accepts: watch::Sender<bool>,
    on: watch::Sender<bool>,
    level: watch::Sender<u8>,
    /// Les adresses demandées à la télécommande.
    asked: mpsc::UnboundedSender<String>,
}

/// Répond à une question par connexion, comme ces téléviseurs.
async fn pages(port: u16, answer: impl Fn(&str) -> String) {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut received = Vec::new();
        while !matches!(received.windows(4).position(|end| end == b"\r\n\r\n"), Some(end)
            if !received.starts_with(b"POST") || received.len() > end + 4 && received.ends_with(b"Envelope>"))
        {
            if !matches!(stream.read_buf(&mut received).await, Ok(1..)) {
                break;
            }
        }
        // La maison a raccroché avant de demander.
        if received.is_empty() {
            continue;
        }
        let body = answer(&String::from_utf8(received).unwrap());
        let page = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let _ = stream.write_all(page.as_bytes()).await;
    }
}

impl Samsung {
    fn start() -> (Self, mpsc::UnboundedReceiver<String>) {
        let (asked, heard) = mpsc::unbounded_channel();
        let tv = Self {
            accepts: watch::Sender::new(false),
            on: watch::Sender::new(true),
            level: watch::Sender::new(12),
            asked,
        };
        let on = tv.on.clone();
        tokio::spawn(pages(8001, move |_| {
            let power = if *on.borrow() { "on" } else { "standby" };
            json!({"device": {"PowerState": power, "modelName": "QN65Q60RAFXZA", "wifiMac": "64:1c:b0:01:02:03"}})
                .to_string()
        }));
        let level = tv.level.clone();
        tokio::spawn(pages(9197, move |question| {
            if let Some((_, wanted)) = question.split_once("<DesiredVolume>") {
                level.send_replace(wanted.split('<').next().unwrap().parse().unwrap());
            }
            if question.starts_with("GET /dmr ") {
                let kind = "urn:schemas-upnp-org:service:RenderingControl:1";
                return format!("<service><serviceType>{kind}</serviceType><controlURL>/son</controlURL></service>");
            }
            assert!(question.starts_with("POST /son "), "{question}");
            format!("<CurrentVolume>{}</CurrentVolume><CurrentMute>0</CurrentMute>", *level.borrow())
        }));
        tokio::spawn(tv.clone().remote());
        (tv, heard)
    }

    async fn remote(self) {
        let own = PeerIdentity::create().unwrap();
        let (listener, acceptor) = listen(8002, &own, false).await;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let Ok(stream) = acceptor.accept(stream).await else { continue };
            let tv = self.clone();
            tokio::spawn(async move {
                let mut path = String::new();
                let read = |request: &Request, response: Response| {
                    path = request.uri().to_string();
                    Ok(response)
                };
                let mut socket = tokio_tungstenite::accept_hdr_async(stream, read).await.unwrap();
                let known = path.ends_with("&token=20261231");
                let _ = tv.asked.send(path);
                // Il parle d'autre chose avant de savoir.
                socket.send(Message::text(json!({"event": "ed.edenTV.update"}).to_string())).await.unwrap();
                if !known && tv.accepts.subscribe().wait_for(|yes| *yes).await.is_err() {
                    return;
                }
                let welcome = json!({"event": "ms.channel.connect", "data": {"token": "20261231", "clients": []}});
                socket.send(Message::text(welcome.to_string())).await.unwrap();
                while let Some(Ok(message)) = socket.next().await {
                    let Message::Text(text) = message else { continue };
                    let sent: Value = serde_json::from_str(&text).unwrap();
                    if sent["params"]["DataOfCmd"] == "KEY_POWER" {
                        tv.on.send_modify(|on| *on = !*on);
                    }
                }
            });
        }
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2, et les ports 8001, 8002 et 9197"]
async fn a_samsung_television_is_accepted_and_driven() {
    let folder = Folder::new("samsung");
    let (television, mut asked) = Samsung::start();
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &built("extensions/samsung-tv", "samsung_tv")).await;

    let peers = "extensions/samsung-tv/peers";
    let own = json!({"host": "127.0.0.1", "name": "Salon"});
    assert_eq!(http(&url, "POST", peers, &cookie, &own).await.0, 201);
    let waiting = state(&url, &cookie, |message| progress(message, "samsung-tv") == "needs_code").await;
    assert_eq!((&waiting["linked"][0]["consent"], device(&waiting, "Salon")), (&json!(true), None));
    // La demande a disparu de l'écran : elle peut revenir.
    let again = format!("{peers}/{}/code", waiting["linked"][0]["nodes"][0]["address"].as_str().unwrap());
    assert_eq!(http(&url, "PUT", &again, &cookie, &json!({"code": null})).await.0, 204);
    television.accepts.send_replace(true);
    let ready = |message: &Value| {
        let tv = device(message, "Salon");
        tv.is_some_and(|tv| message["states"][&tv].as_array().is_some_and(|states| states.len() == 2))
    };
    let home = state(&url, &cookie, ready).await;
    let tv = device(&home, "Salon").unwrap();
    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, &tv, "set_volume", json!(30)).await;
    assert_eq!(*television.level.borrow(), 30);
    run(&mut screen, &tv, "set_power", json!(false)).await;
    run(&mut screen, &tv, "set_power", json!(true)).await;
    assert!(*television.on.borrow());

    // Après un redémarrage, le jeton suffit : rien ne s'affiche.
    drop(server);
    television.accepts.send_replace(false);
    while asked.try_recv().is_ok() {}
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, ready).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    let path = timeout(Duration::from_secs(20), asked.recv()).await.unwrap().unwrap();
    assert!(path.contains("name=R2Vua2Fubw==&token="), "{path}");
    run(&mut screen, &tv, "set_volume", json!(5)).await;
    assert_eq!(http(&url, "DELETE", again.trim_end_matches("/code"), &cookie, &Value::Null).await.0, 204);
    state(&url, &cookie, |message| message["home"]["devices"] == json!([])).await;
}

/// Une Apple TV branchée au réseau : son port change à chaque démarrage.
struct Plugged {
    apple: Arc<Mutex<Apple>>,
    network: ServiceDaemon,
    serving: tokio::task::JoinHandle<()>,
}

impl Plugged {
    async fn start(apple: Arc<Mutex<Apple>>, host: &str) -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let network = ServiceDaemon::new().unwrap();
        for (name, port, model) in [("Salon", port, "AppleTV14,1"), ("Mac", 9, "MacBookPro18,1")] {
            let about = [("rpmd", model), ("rpfl", "0x627B2")];
            let host = format!("{}{host}.", if name == "Mac" { "mac-" } else { "" });
            let service = ServiceInfo::new("_companion-link._tcp.local.", name, &host, "", port, &about[..]).unwrap();
            network.register(service.enable_addr_auto()).unwrap();
        }
        let own = Arc::clone(&apple);
        let serving = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                own.lock().unwrap().opened();
                let mut piece = [0; 4096];
                while let Ok(length @ 1..) = stream.read(&mut piece).await {
                    let reply = own.lock().unwrap().heard(&piece[..length]);
                    if stream.write_all(&reply).await.is_err() {
                        break;
                    }
                }
            }
        });
        Self { apple, network, serving }
    }

    fn unplug(self) -> Arc<Mutex<Apple>> {
        self.serving.abort();
        let stopped = self.network.shutdown().unwrap();
        while stopped.recv_timeout(Duration::from_secs(2)).is_ok() {}
        self.apple
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2, et un réseau qui laisse passer la découverte"]
async fn an_apple_tv_is_found_paired_and_followed() {
    let folder = Folder::new("apple");
    let host = format!("genkano-essai-{}.local", std::process::id());
    let plugged = Plugged::start(Arc::new(Mutex::new(Apple::new("4821"))), &host).await;
    plugged.apple.lock().unwrap().volume = Some(0.2);
    let (server, url, code) = start_server_with(&["--esphome"], &folder, true);
    let person = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, cookie) = http(&url, "POST", "setup", "", &person).await;
    install(&url, &cookie, &built("extensions/apple-tv", "apple_tv")).await;

    // Le Mac s'annonce sous le même nom : il n'est pas proposé.
    let peers = "extensions/apple-tv/peers";
    let found = read(&url, &format!("{peers}/found"), &cookie).await;
    let ours: Vec<_> = found.as_array().unwrap().iter().filter(|peer| peer["host"].as_str() == Some(&host)).collect();
    assert_eq!(ours, [&json!({"name": "Salon", "model": "AppleTV14,1", "host": host, "added": false})], "{found}");
    assert!(!found.to_string().contains("MacBook"));
    let absent = json!({"host": "genkano-absent.local"});
    assert_eq!(http(&url, "POST", peers, &cookie, &absent).await.0, 502);

    let own = json!({"host": host, "name": "Salon"});
    assert_eq!(http(&url, "POST", peers, &cookie, &own).await.0, 201);
    let waiting = state(&url, &cookie, |message| progress(message, "apple-tv") == "needs_code").await;
    let pairing = format!("{peers}/{}/code", waiting["linked"][0]["nodes"][0]["address"].as_str().unwrap());
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": "1111"})).await.0, 422);
    state(&url, &cookie, |message| progress(message, "apple-tv") == "needs_code").await;
    assert_eq!(http(&url, "PUT", &pairing, &cookie, &json!({"code": "4821"})).await.0, 204);
    let ready = |message: &Value| {
        let tv = device(message, "Salon");
        tv.is_some_and(|tv| message["states"][&tv].as_array().is_some_and(|states| states.len() == 2))
    };
    let home = state(&url, &cookie, ready).await;
    let tv = device(&home, "Salon").unwrap();
    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, &tv, "set_power", json!(false)).await;
    assert!(!plugged.apple.lock().unwrap().awake);
    run(&mut screen, &tv, "set_power", json!(true)).await;
    run(&mut screen, &tv, "set_playing", json!(true)).await;
    run(&mut screen, &tv, "set_playing", json!(false)).await;

    // Redémarrées toutes les deux : un autre port, et aucun code.
    drop(server);
    let apple = plugged.unplug();
    let _plugged = Plugged::start(apple, &host).await;
    let (_server, url, _) = start_server_with(&["--esphome"], &folder, false);
    state(&url, &cookie, ready).await;
    let mut screen = open(&url, &cookie).await.unwrap();
    run(&mut screen, &tv, "set_power", json!(false)).await;
    assert_eq!(http(&url, "DELETE", pairing.trim_end_matches("/code"), &cookie, &Value::Null).await.0, 204);
    state(&url, &cookie, |message| message["home"]["devices"] == json!([])).await;
}
