//! Les programmes réels et une interface réduite à l'essentiel pour les essais.
// Chaque essai n'utilise qu'une partie de ce fichier.
#![allow(clippy::unwrap_used, dead_code)]

#[path = "../../../extension/tests/support/mod.rs"]
mod extensions;

#[allow(unused_imports)]
pub use extensions::{built, built_simulated, shipped};

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Un programme arrêté brutalement à la fin de l'essai, comme par une coupure
/// de courant.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    /// Toute la mémoire occupée, y compris les parties du programme déjà lues.
    pub fn memory_mb(&self) -> f64 {
        self.status_mb("VmRSS:")
    }

    /// La mémoire que le système ne peut pas reprendre : le reste est une copie
    /// du fichier du programme, relue au besoin.
    pub fn private_mb(&self) -> f64 {
        self.status_mb("RssAnon:")
    }

    fn status_mb(&self, name: &str) -> f64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.0.id())).unwrap();
        let line = status.lines().find_map(|line| line.strip_prefix(name)).unwrap();
        line.trim().trim_end_matches(" kB").parse::<f64>().unwrap() / 1024.0
    }
}

/// Un dossier effacé à la fin de l'essai.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("genkano-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Lance le programme avec un courtier et l'extension Zigbee livrée.
pub fn start_server(broker: u16, folder: &Folder, first: bool) -> (Running, String, String) {
    let shipped = shipped();
    let sources = ["--zigbee2mqtt", &format!("127.0.0.1:{broker}"), "--extensions", shipped.to_str().unwrap()];
    start_server_with(&sources, folder, first)
}

/// Lance le programme. Rend l'adresse en direct et le code du premier compte.
pub fn start_server_with(sources: &[&str], folder: &Folder, first: bool) -> (Running, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_genkano"));
    command.args(["--address", "127.0.0.1:0"]).args(sources);
    command.arg("--data").arg(folder.0.join("maison.db")).stdout(Stdio::piped()).stderr(Stdio::null());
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

/// Lance un vrai courtier.
pub async fn start_broker(port: u16, folder: &Folder) -> Running {
    // Sans ce réglage, Mosquitto retient lui-même les messages jusqu'à 40 ms.
    let settings = folder.0.join("mosquitto.conf");
    std::fs::write(&settings, format!("listener {port} 127.0.0.1\nallow_anonymous true\nset_tcp_nodelay true\n"))
        .unwrap();
    let mut mosquitto = Command::new("mosquitto");
    mosquitto.arg("-c").arg(settings).stdout(Stdio::null()).stderr(Stdio::null());
    let mut broker = Running(mosquitto.spawn().unwrap());
    sleep(Duration::from_millis(300)).await;
    assert!(broker.0.try_wait().unwrap().is_none(), "Mosquitto s'est arrêté");
    broker
}

/// Envoie une requête HTTP simple et rend toute la réponse.
pub async fn exchange(url: &str, method: &str, path: &str, cookie: &str, body: &[u8]) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = url.trim_start_matches("ws://").split('/').next().unwrap();
    let mut stream = TcpStream::connect(host).await.unwrap();
    let request = format!(
        "{method} /api/v1/{path} HTTP/1.1\r\nhost: {host}\r\ncookie: {cookie}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(&[request.as_bytes(), body].concat()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

/// Envoie une requête HTTP simple et rend l'état et le cookie reçus.
pub async fn http(url: &str, method: &str, path: &str, cookie: &str, body: &Value) -> (u16, String) {
    let response = exchange(url, method, path, cookie, body.to_string().as_bytes()).await;
    let status = response.split(' ').nth(1).unwrap().parse().unwrap();
    let cookie = response.lines().find_map(|line| line.strip_prefix("set-cookie: ")).unwrap_or_default();
    (status, cookie.split(';').next().unwrap().to_owned())
}

/// Envoie une requête et lit sa réponse JSON.
pub async fn post(url: &str, path: &str, body: &Value) -> Value {
    let response = exchange(url, "POST", path, "", body.to_string().as_bytes()).await;
    serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
}

/// Installe une extension et l'accepte pour toute la maison.
pub async fn install(url: &str, cookie: &str, program: &[u8]) {
    let response = exchange(url, "POST", "extensions", cookie, program).await;
    let shown = response.split_once("\r\n\r\n").unwrap().1;
    let shown: Value = serde_json::from_str(shown).unwrap_or_else(|_| panic!("{response}"));
    let choice = serde_json::json!({"permissions": shown["permissions"], "devices": "all", "enabled": true});
    let path = format!("extensions/{}", shown["id"].as_str().unwrap());
    assert_eq!(http(url, "PUT", &path, cookie, &choice).await.0, 200, "{shown}");
}

/// Lit une réponse JSON.
pub async fn read(url: &str, path: &str, cookie: &str) -> Value {
    let response = exchange(url, "GET", path, cookie, b"null").await;
    serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
}

/// Ouvre la connexion en direct.
pub async fn open(url: &str, cookie: &str) -> Result<Socket, Error> {
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("cookie", cookie.parse().unwrap());
    connect_async(request).await.map(|(socket, _)| socket)
}

/// Attend le premier message voulu.
pub async fn wait_for(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    wait_longer_for(socket, Duration::from_secs(20), wanted).await
}

/// Attend le premier message voulu, quand il demande un long calcul.
pub async fn wait_longer_for(socket: &mut Socket, time: Duration, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    let search = async {
        loop {
            if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                last = serde_json::from_str(&text).unwrap();
                if wanted(&last) {
                    return;
                }
            }
        }
    };
    let found = timeout(time, search).await.is_ok();
    assert!(found, "message attendu jamais reçu, dernier : {last:.300}");
    last
}
