//! Relie le contrôleur au serveur Matter.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use rusty_home_link::{Closed, RequestError};
use rusty_home_model::{Command, CommandId, DeviceId};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use crate::Update;
use crate::controller::{Controller, Output};
use crate::network::Request;

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(10);
const SEND: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(5);
/// Un serveur qui ne répond plus aux pings est considéré comme coupé.
const SILENCE: Duration = Duration::from_secs(12);
const QUEUE: usize = 1024;

/// L'adresse du serveur Matter.
#[derive(Debug, Clone)]
pub struct Config {
    /// Nom ou adresse du serveur.
    pub host: String,
    /// Port du serveur.
    pub port: u16,
}

impl Config {
    /// Les réglages habituels pour ce serveur.
    pub fn new(host: impl Into<String>) -> Self {
        Self { host: host.into(), port: 5580 }
    }
}

/// Une demande et qui attend sa réponse.
type Asked = (Request, oneshot::Sender<Result<(), RequestError>>);

/// Envoie des commandes aux appareils. La connexion s'arrête quand toutes les
/// copies ont disparu, ou quand plus personne ne reçoit les changements.
#[derive(Debug, Clone)]
pub struct Matter {
    commands: mpsc::Sender<(CommandId, DeviceId, Command)>,
    requests: mpsc::Sender<Asked>,
}

impl Matter {
    /// Envoie une commande. Son avancement arrive avec les autres changements,
    /// même si elle échoue tout de suite.
    pub async fn send(&self, id: CommandId, device: DeviceId, command: Command) -> Result<(), Closed> {
        self.commands.send((id, device, command)).await.map_err(|_| Closed)
    }

    /// Change le réseau Matter et attend la réponse du serveur. Un ajout peut
    /// prendre trois minutes.
    pub async fn request(&self, request: Request) -> Result<(), RequestError> {
        let (answer, answered) = oneshot::channel();
        self.requests.send((request, answer)).await.map_err(|_| RequestError::Offline)?;
        answered.await.unwrap_or(Err(RequestError::Offline))
    }
}

/// Se connecte au serveur Matter, et recommence aussi longtemps qu'il le faut.
///
/// Doit être appelée dans un environnement Tokio. Les changements doivent être
/// lus sans tarder : la connexion attend quand leur file est pleine.
pub fn connect(config: Config) -> (Matter, mpsc::Receiver<Update>) {
    let (commands, command_rx) = mpsc::channel(QUEUE);
    let (requests, request_rx) = mpsc::channel(QUEUE);
    let (updates, update_rx) = mpsc::channel(QUEUE);
    tokio::spawn(run(config, command_rx, request_rx, updates));
    (Matter { commands, requests }, update_rx)
}

enum Link {
    Down,
    Message(String),
}

async fn run(
    config: Config,
    mut commands: mpsc::Receiver<(CommandId, DeviceId, Command)>,
    mut requests: mpsc::Receiver<Asked>,
    updates: mpsc::Sender<Update>,
) {
    let mut controller = Controller::default();
    let (link_tx, mut link) = mpsc::channel(QUEUE);
    let (outgoing, outgoing_rx) = mpsc::channel(QUEUE);
    // Le réseau a sa propre tâche : l'interrompre annulerait une connexion en cours.
    let network = tokio::spawn(listen(config, link_tx, outgoing_rx));
    let mut next_request = 0;
    let mut waiting = HashMap::new();
    let mut clock = interval(Duration::from_millis(500));
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    'run: loop {
        let outputs = tokio::select! {
            event = link.recv() => match event {
                Some(Link::Down) => controller.disconnected(now_ms()),
                Some(Link::Message(message)) => controller.message(&message, now_ms()),
                None => break,
            },
            command = commands.recv() => match command {
                Some((id, device, command)) => controller.command(id, device, command, now_ms()),
                None => break,
            },
            Some((request, answer)) = requests.recv() => {
                next_request += 1;
                waiting.insert(next_request, answer);
                controller.request(next_request, request, now_ms())
            }
            _ = clock.tick() => controller.expire(now_ms()),
            () = updates.closed() => break,
        };
        for output in outputs {
            match output {
                Output::Update(update) => {
                    if updates.send(update).await.is_err() {
                        break 'run;
                    }
                }
                Output::Answer { request, result } => {
                    if let Some(answer) = waiting.remove(&request) {
                        // Une erreur veut dire que plus personne n'attend.
                        let _ = answer.send(result);
                    }
                }
                // Le message perdu apparaît comme une commande non confirmée.
                Output::Send(message) => {
                    if outgoing.try_send(message).is_err() {
                        tracing::warn!("message non envoyé au serveur Matter");
                    }
                }
            }
        }
    }
    network.abort();
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Garde la connexion ouverte et transmet les messages dans les deux sens.
async fn listen(config: Config, link: mpsc::Sender<Link>, mut outgoing: mpsc::Receiver<String>) {
    let url = format!("ws://{}:{}/ws", config.host, config.port);
    let mut retry = FIRST_RETRY;
    loop {
        // Un message d'avant la coupure n'a plus de sens.
        while outgoing.try_recv().is_ok() {}
        let reason = match timeout(CONNECT, connect_async_with_config(&url, None, true)).await {
            Ok(Ok((socket, _))) => {
                tracing::info!("connecté au serveur Matter");
                retry = FIRST_RETRY;
                exchange(socket, &link, &mut outgoing).await
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => "aucune réponse".into(),
        };
        tracing::warn!(reason, "serveur Matter injoignable, nouvel essai dans {} s", retry.as_secs());
        if link.send(Link::Down).await.is_err() {
            return;
        }
        sleep(retry).await;
        retry = (retry * 2).min(LONGEST_RETRY);
    }
}

/// Échange des messages jusqu'à la coupure, et rend sa raison.
async fn exchange(mut socket: Socket, link: &mpsc::Sender<Link>, outgoing: &mut mpsc::Receiver<String>) -> String {
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            message = socket.next() => {
                heard = Instant::now();
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if link.send(Link::Message(text.to_string())).await.is_err() {
                            return "arrêt".into();
                        }
                        continue;
                    }
                    Some(Ok(Message::Close(_))) | None => return "connexion fermée".into(),
                    Some(Ok(_)) => continue,
                    Some(Err(error)) => return error.to_string(),
                }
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

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}
