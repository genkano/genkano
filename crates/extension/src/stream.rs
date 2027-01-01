//! Les connexions qu'une extension garde ouvertes avec le service de son compte
//! (WebSocket). L'hôte les chiffre, et n'en rouvre aucune de lui-même.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Url};
use rustls::ClientConfig;
use rustls_pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

use crate::LinkedAccount;
use crate::network::{MAX_RESPONSE, Prepared, TIMEOUT, addresses};
use crate::runtime::bindings::genkano::extension::types;
use crate::tuya::Live;

/// Les connexions ouvertes à la fois.
const MAX_OPEN: usize = 2;
const SEND: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(20);
/// Un service qui ne répond plus aux pings est considéré comme coupé.
const SILENCE: Duration = Duration::from_secs(70);
/// Messages en attente pour un service, et de tous pour l'extension.
const OUTGOING: usize = 32;
const INCOMING: usize = 64;

/// Comment ouvrir une connexion.
pub(crate) enum Asked {
    /// Une WebSocket, avec les en-têtes de l'extension.
    Socket(Prepared),
    /// Les messages d'un compte Tuya, dont l'hôte demande lui-même l'accès.
    Tuya { account: LinkedAccount, client: Client, prepared: Prepared },
}

/// Ce qui arrive d'une connexion.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Opened,
    Message(Vec<u8>),
    Closed,
}

impl Heard {
    /// Comme une réponse à la demande qui l'a ouverte.
    fn answer(self, request: u32) -> types::Answer {
        let response = |status, body| Ok(types::Response { status, headers: Vec::new(), body });
        let response = match self {
            Self::Opened => response(101, Vec::new()),
            Self::Message(body) => response(200, body),
            Self::Closed => Err(types::RequestFailure::Unreachable),
        };
        types::Answer { request, response }
    }
}

struct Open {
    outgoing: mpsc::Sender<String>,
    online: bool,
    task: JoinHandle<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Les connexions d'une extension. Elles se ferment avec elle.
pub(crate) struct Streams {
    tls: Arc<ClientConfig>,
    open: BTreeMap<u32, Open>,
    events: mpsc::Sender<(u32, Heard)>,
    received: mpsc::Receiver<(u32, Heard)>,
}

impl Streams {
    pub(crate) fn new(tls: Arc<ClientConfig>) -> Self {
        let (events, received) = mpsc::channel(INCOMING);
        Self { tls, open: BTreeMap::new(), events, received }
    }

    /// Ouvre une connexion sous ce numéro. Rend faux s'il y en a déjà trop.
    pub(crate) fn open(&mut self, number: u32, asked: Asked) -> bool {
        if self.open.len() >= MAX_OPEN {
            return false;
        }
        let (outgoing, received) = mpsc::channel(OUTGOING);
        let (tls, events) = (Arc::clone(&self.tls), self.events.clone());
        let task = tokio::spawn(async move {
            let reason = match asked {
                Asked::Socket(prepared) => listen(number, tls, prepared, &events, received).await,
                Asked::Tuya { account, client, prepared } => match Live::open(&account, client, tls, prepared).await {
                    Ok(live) => {
                        let heard = async |heard| events.send((number, heard)).await.is_ok();
                        if heard(Heard::Opened).await {
                            live.listen(|body| heard(Heard::Message(body)), received).await
                        } else {
                            "arrêt".into()
                        }
                    }
                    Err(reason) => {
                        tracing::warn!(reason, "Tuya n'ouvre pas l'accès à ses messages");
                        reason
                    }
                },
            };
            tracing::debug!(reason, "connexion d'une extension fermée");
            let _ = events.send((number, Heard::Closed)).await;
        });
        self.open.insert(number, Open { outgoing, online: false, task });
        true
    }

    /// Rend `None` si la connexion n'est pas ouverte, et faux si trop de messages attendent.
    pub(crate) fn send(&self, number: u32, message: String) -> Option<bool> {
        let open = self.open.get(&number).filter(|open| open.online)?;
        Some(open.outgoing.try_send(message).is_ok())
    }

    pub(crate) fn close(&mut self, number: u32) {
        self.open.remove(&number);
    }

    /// La prochaine nouvelle. Peut être abandonné sans rien perdre.
    pub(crate) async fn next(&mut self) -> types::Answer {
        loop {
            let Some((number, heard)) = self.received.recv().await else { return std::future::pending().await };
            // Fermée par l'extension : elle n'en attend plus rien.
            let Some(open) = self.open.get_mut(&number) else { continue };
            match heard {
                Heard::Opened => open.online = true,
                Heard::Closed => drop(self.open.remove(&number)),
                Heard::Message(_) => {}
            }
            return heard.answer(number);
        }
    }
}

trait Wire: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Wire for T {}

/// Joint le serveur, sans qu'un nom d'Internet puisse mener à la maison.
async fn reach(tls: Arc<ClientConfig>, url: &Url) -> io::Result<Box<dyn Wire>> {
    let host = url.host_str().ok_or(io::ErrorKind::InvalidInput)?;
    let port = url.port_or_known_default().ok_or(io::ErrorKind::InvalidInput)?;
    let bare = host.trim_matches(['[', ']']);
    let stream = TcpStream::connect(&*addresses(bare, port).await?).await?;
    stream.set_nodelay(true)?;
    if url.scheme() == "http" {
        return Ok(Box::new(stream));
    }
    let name = ServerName::try_from(bare.to_owned()).map_err(io::Error::other)?;
    Ok(Box::new(TlsConnector::from(tls).connect(name, stream).await?))
}

type Socket = WebSocketStream<Box<dyn Wire>>;

async fn greet(tls: Arc<ClientConfig>, asked: Prepared) -> Result<Socket, Error> {
    let (url, headers) = asked.parts();
    // « http » devient « ws », et « https » devient « wss ».
    let mut request = url.as_str().replacen("http", "ws", 1).into_client_request()?;
    request.headers_mut().extend(headers);
    let config = WebSocketConfig::default().max_message_size(Some(MAX_RESPONSE)).max_frame_size(Some(MAX_RESPONSE));
    let (socket, _) = client_async_with_config(request, reach(tls, &url).await?, Some(config)).await?;
    Ok(socket)
}

/// Garde la connexion ouverte jusqu'à la coupure, et rend sa raison.
async fn listen(
    number: u32,
    tls: Arc<ClientConfig>,
    asked: Prepared,
    events: &mpsc::Sender<(u32, Heard)>,
    mut outgoing: mpsc::Receiver<String>,
) -> String {
    let mut socket = match timeout(TIMEOUT, greet(tls, asked)).await {
        Ok(Ok(socket)) => socket,
        Ok(Err(error)) => return error.to_string(),
        Err(_) => return "aucune réponse".into(),
    };
    let stopped = || "arrêt".to_owned();
    if events.send((number, Heard::Opened)).await.is_err() {
        return stopped();
    }
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            message = socket.next() => {
                let body = match message {
                    Some(Ok(Message::Text(text))) => Some(text.as_bytes().to_vec()),
                    Some(Ok(Message::Binary(bytes))) => Some(bytes.to_vec()),
                    Some(Ok(Message::Close(_))) | None => return "connexion fermée".into(),
                    Some(Ok(_)) => None,
                    Some(Err(error)) => return error.to_string(),
                };
                if let Some(body) = body && events.send((number, Heard::Message(body))).await.is_err() {
                    return stopped();
                }
                heard = Instant::now();
                continue;
            }
            message = outgoing.recv() => match message {
                Some(message) => Message::text(message),
                None => return stopped(),
            },
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE {
                    return "aucune réponse".into();
                }
                Message::Ping(Default::default())
            }
        };
        let sent = timeout(SEND, socket.send(message)).await;
        if let Err(error) = sent.unwrap_or(Err(Error::ConnectionClosed)) {
            return error.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_hdr_async;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    use super::*;
    use crate::network::{public_roots, tls};
    use crate::runtime::bindings::genkano::extension::network;

    fn asked(url: String) -> Prepared {
        let headers = vec![types::Header { name: "authorization".into(), value: "Bearer un".into() }];
        network::Request { method: network::Method::Get, url, headers, body: Vec::new() }.try_into().unwrap()
    }

    fn status(answer: &types::Answer) -> (u32, Option<u16>) {
        (answer.request, answer.response.as_ref().ok().map(|response| response.status))
    }

    #[tokio::test]
    async fn a_connection_stays_open_until_someone_closes_it() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/client/?hub=a", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let check = |request: &Request, response: Response| {
                    assert_eq!(request.uri(), "/client/?hub=a");
                    assert_eq!(request.headers()["authorization"], "Bearer un");
                    Ok(response)
                };
                let mut socket = accept_hdr_async(stream, check).await.unwrap();
                tokio::spawn(async move {
                    while let Some(Ok(message)) = socket.next().await {
                        match message {
                            Message::Text(text) if text == "fin" => break,
                            Message::Text(_) => socket.send(message).await.unwrap(),
                            _ => {}
                        }
                    }
                });
            }
        });
        let mut streams = Streams::new(tls(public_roots()).unwrap());
        assert!(streams.open(1, Asked::Socket(asked(url.clone()))));
        assert_eq!(streams.send(1, "trop tôt".into()), None);
        assert_eq!(status(&streams.next().await), (1, Some(101)));
        assert_eq!(streams.send(1, "bonjour".into()), Some(true));
        assert_eq!(streams.next().await.response.unwrap().body, b"bonjour");

        assert!(streams.open(2, Asked::Socket(asked(url.clone()))));
        assert!(!streams.open(3, Asked::Socket(asked(url))));
        assert_eq!(status(&streams.next().await), (2, Some(101)));
        // Une connexion fermée par l'extension ne dit plus rien.
        streams.send(2, "perdu".into());
        streams.close(2);
        streams.send(1, "fin".into());
        assert_eq!(status(&streams.next().await), (1, None));
        assert_eq!(streams.send(1, "trop tard".into()), None);
    }
}
