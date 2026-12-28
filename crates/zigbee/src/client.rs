//! Relie le pont au courtier MQTT.

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rumqttc::{AsyncClient, ClientError, Event, EventLoop, MqttOptions, NetworkOptions, Packet, Publish, QoS};
use rusty_home_model::{Command, CommandId, DeviceId};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{MissedTickBehavior, interval, sleep};

use crate::bridge::{Bridge, Output, Update};
use crate::network::{Request, RequestError};

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
/// La liste des appareils d'une grande maison dépasse le mébioctet.
const MAX_PACKET: usize = 32 * 1024 * 1024;
/// Messages en attente d'envoi : une demande par appareil à la connexion.
const REQUESTS: usize = 4096;
/// Un courtier qui se tait deux fois plus longtemps est considéré comme coupé.
const KEEP_ALIVE: Duration = Duration::from_secs(5);
const QUEUE: usize = 1024;

/// L'adresse du courtier MQTT et le sujet de Zigbee2MQTT.
#[derive(Debug, Clone)]
pub struct Config {
    /// Nom ou adresse du courtier.
    pub host: String,
    /// Port du courtier.
    pub port: u16,
    /// Nom de ce client, unique sur le courtier.
    pub client_id: String,
    /// Compte, si le courtier en demande un.
    pub credentials: Option<Credentials>,
    /// Le réglage `base_topic` de Zigbee2MQTT.
    pub base_topic: String,
}

impl Config {
    /// Les réglages habituels pour ce courtier.
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port: 1883,
            client_id: "rusty-home".into(),
            credentials: None,
            base_topic: "zigbee2mqtt".into(),
        }
    }
}

/// Un compte MQTT.
#[derive(Clone)]
pub struct Credentials {
    /// Nom du compte.
    pub username: String,
    /// Mot de passe, jamais affiché.
    pub password: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials").field("username", &self.username).finish_non_exhaustive()
    }
}

/// La connexion est arrêtée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

impl fmt::Display for Closed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("la connexion à Zigbee2MQTT est arrêtée")
    }
}

impl std::error::Error for Closed {}

/// Envoie des commandes aux appareils. La connexion s'arrête quand toutes les
/// copies ont disparu, ou quand plus personne ne reçoit les changements.
#[derive(Debug, Clone)]
pub struct Zigbee {
    commands: mpsc::Sender<(CommandId, DeviceId, Command)>,
    requests: mpsc::Sender<Asked>,
}

/// Une demande et qui attend sa réponse.
type Asked = (Request, oneshot::Sender<Result<(), RequestError>>);

impl Zigbee {
    /// Envoie une commande. Son avancement arrive avec les autres changements,
    /// même si elle échoue tout de suite.
    pub async fn send(&self, id: CommandId, device: DeviceId, command: Command) -> Result<(), Closed> {
        self.commands.send((id, device, command)).await.map_err(|_| Closed)
    }

    /// Change le réseau Zigbee et attend la réponse de Zigbee2MQTT.
    pub async fn request(&self, request: Request) -> Result<(), RequestError> {
        let (answer, answered) = oneshot::channel();
        self.requests.send((request, answer)).await.map_err(|_| RequestError::Offline)?;
        answered.await.unwrap_or(Err(RequestError::Offline))
    }
}

/// Se connecte à Zigbee2MQTT, et recommence aussi longtemps qu'il le faut.
///
/// Doit être appelée dans un environnement Tokio. Les changements doivent être
/// lus sans tarder : la connexion attend quand leur file est pleine.
pub fn connect(config: Config) -> (Zigbee, mpsc::Receiver<Update>) {
    let mut options = MqttOptions::new(config.client_id, config.host, config.port);
    options.set_keep_alive(KEEP_ALIVE).set_max_packet_size(MAX_PACKET, MAX_PACKET);
    if let Some(Credentials { username, password }) = config.credentials {
        options.set_credentials(username, password);
    }
    let (client, mut events) = AsyncClient::new(options, REQUESTS);
    // Une commande part tout de suite, sans attendre d'être groupée avec d'autres.
    let mut network = NetworkOptions::new();
    network.set_tcp_nodelay(true);
    events.set_network_options(network);
    let (commands, command_rx) = mpsc::channel(QUEUE);
    let (requests, request_rx) = mpsc::channel(QUEUE);
    let (updates, update_rx) = mpsc::channel(QUEUE);
    tokio::spawn(run(Bridge::new(config.base_topic), client, events, command_rx, request_rx, updates));
    (Zigbee { commands, requests }, update_rx)
}

enum Link {
    Up,
    Down,
    Message(Publish),
}

async fn run(
    mut bridge: Bridge,
    client: AsyncClient,
    events: EventLoop,
    mut commands: mpsc::Receiver<(CommandId, DeviceId, Command)>,
    mut requests: mpsc::Receiver<Asked>,
    updates: mpsc::Sender<Update>,
) {
    let (link_tx, mut link) = mpsc::channel(QUEUE);
    // Le réseau a sa propre tâche : l'interrompre annulerait une connexion en cours.
    let network = tokio::spawn(listen(events, link_tx));
    // Partir de l'heure évite de reprendre un numéro utilisé avant un redémarrage.
    let mut next_request = now_ms();
    let mut waiting = HashMap::new();
    let mut clock = interval(Duration::from_millis(500));
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    'run: loop {
        let outputs = tokio::select! {
            event = link.recv() => match event {
                Some(Link::Up) => bridge.connected(),
                Some(Link::Down) => bridge.disconnected(now_ms()),
                Some(Link::Message(message)) if message.retain => {
                    bridge.retained(&message.topic, &message.payload, now_ms())
                }
                Some(Link::Message(message)) => bridge.message(&message.topic, &message.payload, now_ms()),
                None => break,
            },
            command = commands.recv() => match command {
                Some((id, device, command)) => bridge.command(id, device, command, now_ms()),
                None => break,
            },
            Some((request, answer)) = requests.recv() => {
                next_request += 1;
                waiting.insert(next_request, answer);
                bridge.request(next_request, &request, now_ms())
            }
            _ = clock.tick() => bridge.expire(now_ms()),
            () = updates.closed() => break,
        };
        for output in outputs {
            let sent = match output {
                Output::Update(update) => {
                    if updates.send(update).await.is_err() {
                        break 'run;
                    }
                    Ok(())
                }
                Output::Answer { request, result } => {
                    if let Some(answer) = waiting.remove(&request) {
                        // Une erreur veut dire que plus personne n'attend.
                        let _ = answer.send(result);
                    }
                    Ok(())
                }
                Output::Publish { topic, payload } => client.try_publish(topic, QoS::AtLeastOnce, false, payload),
                Output::Subscribe(topic) => client.try_subscribe(topic, QoS::AtLeastOnce),
            };
            if let Err(error) = sent {
                log_unsent(&error);
            }
        }
    }
    network.abort();
}

/// Le message perdu apparaît comme une commande non confirmée.
fn log_unsent(error: &ClientError) {
    tracing::warn!(%error, "message MQTT non envoyé");
}

/// Transmet les messages du courtier et rétablit la connexion.
async fn listen(mut events: EventLoop, link: mpsc::Sender<Link>) {
    let mut retry = FIRST_RETRY;
    loop {
        let event = match events.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                tracing::info!("connecté au courtier MQTT");
                retry = FIRST_RETRY;
                Link::Up
            }
            Ok(Event::Incoming(Packet::Publish(message))) => Link::Message(message),
            Ok(_) => continue,
            Err(error) => {
                tracing::warn!(%error, "courtier MQTT injoignable, nouvel essai dans {} s", retry.as_secs());
                if link.send(Link::Down).await.is_err() {
                    return;
                }
                sleep(retry).await;
                retry = (retry * 2).min(LONGEST_RETRY);
                continue;
            }
        };
        if link.send(event).await.is_err() {
            return;
        }
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}
