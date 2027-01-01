//! L'accès depuis Internet, avec un faux `cloudflared` : l'essai entre lui-même
//! par la porte du tunnel, comme le ferait un visiteur.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use ring::hmac;
use serde_json::{Value, json};
use support::{Folder, Running, http, read, shipped, start_server_with};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::sleep;

const NAME: &str = "maison.example.com";

/// Fait une demande par le tunnel. Rend l'état, les en-têtes et le corps.
fn visit(door: &Path, method: &str, path: &str, cookie: &str, more: &str, body: &Value) -> (u16, String, String) {
    let mut stream = UnixStream::connect(door).unwrap();
    let body = body.to_string();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nhost: {NAME}\r\ncookie: {cookie}\r\ncf-connecting-ip: 203.0.113.4\r\n{more}\
         connection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    // D'un seul coup : un refus arrive sans attendre le corps, puis la porte se ferme.
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (head.split(' ').nth(1).unwrap().parse().unwrap(), head.to_owned(), body.to_owned())
}

/// Le code d'une application d'authentification, écrit sans le code du serveur.
fn code(secret: &str, steps: i64) -> String {
    let bits: String = secret
        .bytes()
        .map(|letter| b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".iter().position(|known| *known == letter).unwrap())
        .map(|value| format!("{value:05b}"))
        .collect();
    let key: Vec<u8> = bits
        .as_bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u8::from_str_radix(str::from_utf8(b).unwrap(), 2).unwrap())
        .collect();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() / 30;
    let step = now.checked_add_signed(steps).unwrap();
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key), &step.to_be_bytes());
    let at = usize::from(tag.as_ref()[19] & 15);
    let value = u32::from_be_bytes(tag.as_ref()[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", value % 1_000_000)
}

async fn until(url: &str, cookie: &str, status: &str) {
    for _ in 0..200 {
        if read(url, "remote", cookie).await["status"] == status {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("jamais « {status} » : {}", read(url, "remote", cookie).await);
}

/// Répond comme `cloudflared` relié à Cloudflare.
async fn answer_ready(address: String) {
    let listener = TcpListener::bind(address).await.unwrap();
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut asked = [0; 200];
        let length = stream.read(&mut asked).await.unwrap();
        assert!(asked[..length].starts_with(b"GET /ready "));
        stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await.unwrap();
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_visitor_from_the_internet_needs_a_second_factor() {
    let folder = Folder::new("remote");
    let program = folder.0.join("cloudflared.sh");
    std::fs::write(&program, "#!/bin/sh\necho \"$@\" >args\nenv >env\nexec sleep 600\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (extensions, database) = (shipped(), folder.0.join("maison.db"));
    let sources =
        ["--esphome", "--extensions", extensions.to_str().unwrap(), "--cloudflared", program.to_str().unwrap()];

    let (server, url, first) = start_server_with(&sources, &folder, true);
    let alice = json!({"code": first, "name": "Alice", "password": "mot de passe"});
    let (status, home) = http(&url, "POST", "setup", "", &alice).await;
    assert_eq!(status, 204);
    assert_eq!(read(&url, "remote", &home).await, json!({"hostname": null, "status": "stopped"}));
    // Un relais de la maison ne se fait pas passer pour elle.
    let wrong = json!({"hostname": "maison", "token": "x"});
    assert_eq!(http(&url, "PUT", "remote", &home, &wrong).await.0, 422);
    // Sans vrai jeton, rien ne s'ouvre : Cloudflare refuse, ou reste injoignable.
    let refused = http(&url, "PUT", "remote", &home, &json!({"hostname": NAME, "token": "faux"})).await.0;
    assert!([422, 502].contains(&refused), "{refused}");
    assert_eq!(read(&url, "remote", &home).await["hostname"], Value::Null);

    // Le tunnel que l'extension aurait préparé.
    drop(server);
    let (account, tunnel) = ("0123456789abcdef0123456789abcdef", "6ff42ae2-765d-4adf-8112-31c55c1551ef");
    let connection = rusqlite::Connection::open(&database).unwrap();
    let query = "INSERT INTO tunnel VALUES (1, ?1, ?2, ?3, 'c2VjcmV0')";
    connection.execute(query, (NAME, account, tunnel)).unwrap();
    drop(connection);
    let (server, url, _) = start_server_with(&sources, &folder, false);
    let _server: Running = server;
    until(&url, &home, "connecting").await;
    let place = folder.0.join("maison.tunnel");
    let door = place.join("door.sock");
    for _ in 0..50 {
        if place.join("env").exists() {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }

    // Le programme reçoit ses réglages, et rien d'autre du serveur.
    let settings: Value = serde_json::from_slice(&std::fs::read(place.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["tunnel"], tunnel);
    assert_eq!(settings["ingress"][0]["hostname"], NAME);
    assert_eq!(settings["ingress"][0]["service"], format!("unix:{}", door.display()));
    let secret = std::fs::metadata(place.join("credentials.json")).unwrap();
    assert_eq!(secret.permissions().mode() & 0o777, 0o600);
    assert!(!std::fs::read_to_string(place.join("env")).unwrap().contains("CARGO"));
    tokio::spawn(answer_ready(settings["metrics"].as_str().unwrap().to_owned()));
    until(&url, &home, "online").await;

    // La session de la maison ne vaut rien dehors, et le mot de passe ne suffit pas.
    let session = |cookie: &str| visit(&door, "GET", "/api/v1/session", cookie, "", &Value::Null).2;
    assert_eq!(session(&home), r#"{"status":"signed_out"}"#);
    let enter = |code: Option<String>| {
        let body = json!({"name": "Alice", "password": "mot de passe", "code": code});
        visit(&door, "POST", "/api/v1/session", "", "", &body)
    };
    assert_eq!(enter(None).0, 403);
    assert_eq!(visit(&door, "POST", "/api/v1/setup", "", "", &alice).0, 403);

    // Alice relie son téléphone depuis la maison.
    let shown = support::exchange(&url, "POST", "second-factor", &home, br#"{"password":"mot de passe"}"#).await;
    let shown: Value = serde_json::from_str(shown.split_once("\r\n\r\n").unwrap().1).unwrap();
    let phone = shown["secret"].as_str().unwrap();
    assert!(shown["path"].as_str().unwrap().starts_with("M0 0h1v1h-1z"));
    let paired = http(&url, "PUT", "second-factor", &home, &json!({"code": code(phone, -1)})).await.0;
    assert_eq!(paired, 204);

    assert_eq!(enter(None).0, 428);
    assert_eq!(enter(Some("000000x".into())).0, 403);
    let (status, head, _) = enter(Some(code(phone, 0)));
    assert_eq!(status, 204);
    let cookie = head.lines().find_map(|line| line.strip_prefix("set-cookie: ")).unwrap();
    assert!(cookie.ends_with("; Secure"), "{cookie}");
    let away = cookie.split(';').next().unwrap();
    assert!(session(away).contains("Alice"));
    // De dehors, les accès ne changent pas.
    for (method, path) in [("DELETE", "/api/v1/remote"), ("POST", "/api/v1/second-factor")] {
        assert_eq!(visit(&door, method, path, away, "", &json!({"password": "mot de passe"})).0, 403, "{path}");
    }

    // Une visite en clair repart chiffrée, et une autre page ne commande rien.
    let (status, head, _) = visit(&door, "GET", "/plan/?a=1", "", "x-forwarded-proto: http\r\n", &Value::Null);
    assert_eq!(status, 308);
    assert!(head.contains(&format!("location: https://{NAME}/plan/?a=1")), "{head}");
    let other = visit(&door, "GET", "/api/v1/session", away, "origin: https://pirate.example\r\n", &Value::Null);
    assert_eq!(other.0, 403);

    // Fermer l'accès ferme la porte.
    assert_eq!(http(&url, "DELETE", "remote", &home, &Value::Null).await.0, 204);
    until(&url, &home, "stopped").await;
    assert!(UnixStream::connect(&door).is_err());
}
