//! Le serveur Matter de la maison. L'hôte garde la connexion, et une extension
//! n'y parle qu'avec la permission `matter`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use crate::runtime::bindings::genkano::extension::types;

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(10);
const SEND: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(5);
/// Un serveur qui ne répond plus aux pings est considéré comme coupé.
const SILENCE: Duration = Duration::from_secs(12);
const OUTGOING: usize = 1024;
/// La description d'une grande maison doit tenir dans la mémoire de l'extension.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;

/// L'adresse du serveur Matter.
#[derive(Debug, Clone)]
pub struct MatterServer {
    /// Nom ou adresse.
    pub host: String,
    /// Port, d'habitude 5580.
    pub port: u16,
}

/// La connexion d'une extension. Elle se ferme quand cette valeur disparaît.
pub(crate) struct Connection {
    outgoing: mpsc::Sender<String>,
    online: bool,
    task: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Connection {
    /// Joint le serveur, et recommence aussi longtemps qu'il le faut.
    pub(crate) fn open(server: MatterServer, label: Arc<str>, events: mpsc::Sender<types::Event>) -> Self {
        let (outgoing, received) = mpsc::channel(OUTGOING);
        Self { outgoing, online: false, task: tokio::spawn(listen(server, label, events, received)) }
    }

    /// Retient l'état annoncé à l'extension.
    pub(crate) fn seen(&mut self, event: &types::Event) {
        if let types::Event::Matter(online) = event {
            self.online = *online;
        }
    }

    pub(crate) fn is_online(&self) -> bool {
        self.online
    }

    pub(crate) fn send(&self, message: String) -> bool {
        self.outgoing.try_send(message).is_ok()
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Garde la connexion ouverte et transmet les messages dans les deux sens. Une
/// extension lente ralentit la lecture au lieu de perdre un message.
async fn listen(
    server: MatterServer,
    label: Arc<str>,
    events: mpsc::Sender<types::Event>,
    mut outgoing: mpsc::Receiver<String>,
) {
    let url = format!("ws://{}:{}/ws", server.host, server.port);
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let mut retry = FIRST_RETRY;
    loop {
        // Un message d'avant la coupure n'a plus de sens.
        while outgoing.try_recv().is_ok() {}
        let reason = match timeout(CONNECT, connect_async_with_config(&url, Some(config), true)).await {
            Ok(Ok((socket, _))) => {
                tracing::info!(extension = %label, "connecté au serveur Matter");
                retry = FIRST_RETRY;
                if events.send(types::Event::Matter(true)).await.is_err() {
                    return;
                }
                exchange(socket, &events, &mut outgoing).await
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => "aucune réponse".into(),
        };
        tracing::warn!(extension = %label, reason, "serveur Matter injoignable, nouvel essai dans {} s", retry.as_secs());
        if events.send(types::Event::Matter(false)).await.is_err() {
            return;
        }
        sleep(retry).await;
        retry = (retry * 2).min(LONGEST_RETRY);
    }
}

/// Échange des messages jusqu'à la coupure, et rend sa raison.
async fn exchange(
    mut socket: Socket,
    events: &mpsc::Sender<types::Event>,
    outgoing: &mut mpsc::Receiver<String>,
) -> String {
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            message = socket.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if events.send(types::Event::MatterMessage(text.to_string())).await.is_err() {
                            return "arrêt".into();
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => return "connexion fermée".into(),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return error.to_string(),
                }
                // Le temps passé à attendre l'extension n'est pas un silence du serveur.
                heard = Instant::now();
                continue;
            }
            Some(message) = outgoing.recv() => Message::text(message),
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
