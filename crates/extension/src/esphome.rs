//! Les appareils ESPHome de la maison. L'hôte garde une connexion par appareil,
//! avec son adresse et sa clé : une extension n'y parle qu'avec la permission
//! `esphome`, et ne connaît que leurs adresses matérielles.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use genkano_esphome::session::{self, Message, Upkeep};
use genkano_esphome::wire::{put_varint, varint};
use mdns_sd::{HostnameResolutionEvent, ServiceDaemon, ServiceEvent};
use snow::{Builder, TransportState};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, lookup_host};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};

use crate::runtime::bindings::genkano::extension::types;

/// Le port de l'API native, sauf réglage contraire dans l'appareil.
pub const ESPHOME_PORT: u16 = 6053;
/// Les appareils ESPHome d'une maison.
pub const MAX_BOARDS: usize = 200;

pub(crate) const FIRST_RETRY: Duration = Duration::from_secs(1);
pub(crate) const LONGEST_RETRY: Duration = Duration::from_secs(30);
const RESOLVE: Duration = Duration::from_secs(3);
const CONNECT: Duration = Duration::from_secs(5);
/// Un ESP32 chargé met parfois plusieurs secondes à calculer ses clés.
const GREET: Duration = Duration::from_secs(15);
const SEND: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(15);
const SILENCE: Duration = Duration::from_secs(40);
/// Messages en attente pour un appareil.
const OUTGOING: usize = 256;
/// Le plus long message reçu. Une image de caméra n'est jamais demandée.
const MAX_MESSAGE: usize = 64 * 1024;
/// Le plus long message envoyé.
pub(crate) const MAX_SENT: usize = 32 * 1024;

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"NoiseAPIInit\0\0";
/// Le code de vérification ajouté à chaque message chiffré.
const TAG: usize = 16;
const PLAIN: u8 = 0;
const ENCRYPTED: u8 = 1;

/// La clé de chiffrement d'un appareil. Elle ne s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq)]
pub struct EsphomeKey([u8; 32]);

/// Ce texte n'est pas une clé d'ESPHome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("la clé de chiffrement doit être celle de l'appareil, 44 caractères finissant par « = »")]
pub struct InvalidKey;

impl FromStr for EsphomeKey {
    type Err = InvalidKey;

    fn from_str(written: &str) -> Result<Self, InvalidKey> {
        let bytes = STANDARD.decode(written.trim()).map_err(|_| InvalidKey)?;
        bytes.try_into().map(Self).map_err(|_| InvalidKey)
    }
}

impl EsphomeKey {
    /// La clé telle qu'elle est écrite dans le fichier de l'appareil.
    pub fn written(&self) -> String {
        STANDARD.encode(self.0)
    }
}

impl fmt::Debug for EsphomeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EsphomeKey(…)")
    }
}

/// Où joindre un appareil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsphomeBoard {
    /// Nom ou adresse.
    pub host: String,
    /// Port, d'habitude [`ESPHOME_PORT`].
    pub port: u16,
    /// Sa clé, s'il chiffre sa connexion.
    pub key: Option<EsphomeKey>,
}

/// Les appareils de la maison, par adresse matérielle.
pub type EsphomeBoards = Arc<BTreeMap<String, EsphomeBoard>>;

/// Pourquoi un appareil n'est pas relié.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EsphomeError {
    /// Personne ne répond à cette adresse.
    #[error("aucun appareil ne répond à cette adresse")]
    Unreachable,
    /// L'appareil chiffre sa connexion.
    #[error("cet appareil demande sa clé de chiffrement")]
    NeedsKey,
    /// La clé n'est pas la sienne.
    #[error("la clé de chiffrement n'est pas la bonne")]
    WrongKey,
    /// Une clé est donnée, mais l'appareil n'en a pas.
    #[error("cet appareil ne chiffre pas sa connexion, laisse la clé vide")]
    NotEncrypted,
    /// L'appareil demande un ancien mot de passe d'API.
    #[error("cet appareil demande un mot de passe, remplace-le par une clé de chiffrement")]
    WantsPassword,
    /// Autre chose répond.
    #[error("ce qui répond à cette adresse n'est pas un appareil ESPHome")]
    NotEsphome,
    /// Un autre appareil répond à cette adresse.
    #[error("un autre appareil répond à cette adresse")]
    Another,
    /// La connexion s'est fermée.
    #[error("connexion fermée")]
    Closed,
}

/// Qui répond à une adresse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsphomeIdentity {
    /// Son adresse matérielle, comme `7c:9e:bd:00:11:22`.
    pub address: String,
    /// Son nom.
    pub name: String,
}

/// Un appareil trouvé sur le réseau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsphomeFound {
    /// Son adresse matérielle, s'il la donne.
    pub address: Option<String>,
    /// Son nom.
    pub name: String,
    /// Où le joindre.
    pub host: String,
    /// Le port de son API.
    pub port: u16,
    /// Il demande une clé.
    pub encrypted: bool,
}

/// Joint un appareil une seule fois, pour savoir qui il est.
pub async fn esphome_identity(board: &EsphomeBoard) -> Result<EsphomeIdentity, EsphomeError> {
    let (mut channel, identity) = greeted(board).await?;
    channel.leave().await;
    Ok(identity)
}

/// Cherche sur le réseau de la maison, pendant ce temps. Rien n'est trouvé si
/// les messages de découverte ne passent pas, comme dans un conteneur isolé.
pub async fn esphome_found(time: Duration) -> Vec<EsphomeFound> {
    let mut found = BTreeMap::new();
    let Some(finder) = Finder::new() else { return Vec::new() };
    let Ok(events) = finder.0.browse("_esphomelib._tcp.local.") else { return Vec::new() };
    let _ = timeout(time, async {
        while let Ok(event) = events.recv_async().await {
            let ServiceEvent::ServiceResolved(service) = event else { continue };
            let host = service.get_hostname().trim_end_matches('.').to_owned();
            let text = |key| service.get_property_val_str(key).filter(|text| !text.is_empty() && text.len() <= 120);
            let address = text("mac").and_then(spelled);
            let name = text("friendly_name").unwrap_or_else(|| host.trim_end_matches(".local")).to_owned();
            let encrypted = text("api_encryption").is_some();
            if host.len() <= 253 && found.len() < MAX_BOARDS {
                let port = service.get_port();
                found.insert(host.clone(), EsphomeFound { address, name, host, port, encrypted });
            }
        }
    })
    .await;
    found.into_values().collect()
}

/// Écrit `7c9ebd001122` avec ses deux-points.
fn spelled(mac: &str) -> Option<String> {
    let mac = mac.to_ascii_lowercase();
    if mac.len() != 12 || !mac.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs: Vec<_> = (0..6).map(|at| &mac[2 * at..2 * at + 2]).collect();
    Some(pairs.join(":"))
}

/// La découverte des noms en `.local`, arrêtée avec cette valeur.
pub(crate) struct Finder(pub(crate) ServiceDaemon);

impl Finder {
    pub(crate) fn new() -> Option<Self> {
        ServiceDaemon::new().inspect_err(|error| tracing::debug!(%error, "découverte impossible")).ok().map(Self)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

/// Les adresses d'un appareil. Un système sans découverte ne connaît pas les
/// noms en `.local` : Genkano les cherche alors lui-même.
pub(crate) async fn resolved(host: &str, port: u16) -> Vec<SocketAddr> {
    if host.ends_with(".local")
        && let Some(finder) = Finder::new()
        && let Ok(events) = finder.0.resolve_hostname(&format!("{host}."), None)
    {
        let search = async {
            while let Ok(event) = events.recv_async().await {
                if let HostnameResolutionEvent::AddressesFound(_, found) = event {
                    return found.iter().map(mdns_sd::ScopedIp::to_ip_addr).collect();
                }
            }
            Vec::new()
        };
        let mut found: Vec<IpAddr> = timeout(RESOLVE, search).await.unwrap_or_default();
        // Un ESP32 n'écoute souvent qu'en IPv4.
        found.sort_by_key(IpAddr::is_ipv6);
        if !found.is_empty() {
            return found.into_iter().map(|ip| SocketAddr::new(ip, port)).collect();
        }
    }
    match timeout(RESOLVE, lookup_host((host, port))).await {
        Ok(Ok(found)) => found.collect(),
        _ => Vec::new(),
    }
}

/// Une connexion qui découpe, et déchiffre s'il le faut, les messages.
pub(crate) struct Channel {
    stream: TcpStream,
    received: Vec<u8>,
    cipher: Option<Box<TransportState>>,
}

impl Channel {
    async fn open(board: &EsphomeBoard) -> Result<Self, EsphomeError> {
        let mut stream = None;
        for address in resolved(&board.host, board.port).await.into_iter().take(4) {
            if let Ok(Ok(open)) = timeout(CONNECT, TcpStream::connect(address)).await {
                stream = Some(open);
                break;
            }
        }
        let stream = stream.ok_or(EsphomeError::Unreachable)?;
        let _ = stream.set_nodelay(true);
        let mut channel = Self { stream, received: Vec::new(), cipher: None };
        if let Some(key) = &board.key {
            channel.encrypt(key).await?;
        }
        Ok(channel)
    }

    /// Se met d'accord avec l'appareil sur des clés neuves, prouvées par la sienne.
    async fn encrypt(&mut self, key: &EsphomeKey) -> Result<(), EsphomeError> {
        let refused = |_| EsphomeError::NotEsphome;
        let pattern = PATTERN.parse().map_err(refused)?;
        let builder = Builder::new(pattern).prologue(PROLOGUE).and_then(|builder| builder.psk(0, &key.0));
        let mut handshake = builder.and_then(Builder::build_initiator).map_err(refused)?;
        let mut first = [0; 128];
        let length = handshake.write_message(&[], &mut first).map_err(refused)?;
        // Une présentation vide, puis le premier échange, sans attendre.
        let mut frames = framed(&[]);
        frames.extend(framed(&[&[0], &first[..length]].concat()));
        self.write(&frames).await?;
        // Un appareil sans chiffrement répond en clair, ou ferme.
        let hello = self.frame().await.map_err(|error| match error {
            EsphomeError::NeedsKey | EsphomeError::Closed => EsphomeError::NotEncrypted,
            other => other,
        })?;
        if hello.first() != Some(&1) {
            return Err(EsphomeError::NotEsphome);
        }
        let answer = self.frame().await.map_err(|_| EsphomeError::WrongKey)?;
        let Some((0, answer)) = answer.split_first() else { return Err(EsphomeError::WrongKey) };
        handshake.read_message(answer, &mut [0; 128]).map_err(|_| EsphomeError::WrongKey)?;
        self.cipher = Some(Box::new(handshake.into_transport_mode().map_err(refused)?));
        Ok(())
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), EsphomeError> {
        match timeout(SEND, self.stream.write_all(bytes)).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(EsphomeError::Closed),
        }
    }

    pub(crate) async fn send(&mut self, (kind, payload): Message) -> Result<(), EsphomeError> {
        let Some(cipher) = &mut self.cipher else {
            let mut frame = vec![PLAIN];
            put_varint(&mut frame, payload.len() as u64);
            put_varint(&mut frame, kind.into());
            frame.extend(payload);
            return self.write(&frame).await;
        };
        // Un message trop long est refusé avant d'arriver ici.
        let (Ok(kind), Ok(length)) = (u16::try_from(kind), u16::try_from(payload.len())) else { return Ok(()) };
        let clear = [&kind.to_be_bytes(), &length.to_be_bytes(), &payload[..]].concat();
        let mut sealed = vec![0; clear.len() + TAG];
        cipher.write_message(&clear, &mut sealed).map_err(|_| EsphomeError::Closed)?;
        self.write(&framed(&sealed)).await
    }

    /// Le prochain message. Peut être abandonné sans rien perdre.
    async fn next(&mut self) -> Result<Message, EsphomeError> {
        if self.cipher.is_none() {
            loop {
                if let Some(message) = self.plain()? {
                    return Ok(message);
                }
                self.read().await?;
            }
        }
        let sealed = self.frame().await?;
        let mut clear = vec![0; sealed.len()];
        let cipher = self.cipher.as_mut().ok_or(EsphomeError::Closed)?;
        let length = cipher.read_message(&sealed, &mut clear).map_err(|_| EsphomeError::Closed)?;
        let [high, low, _, _, payload @ ..] = &clear[..length] else { return Err(EsphomeError::Closed) };
        Ok((u16::from_be_bytes([*high, *low]).into(), payload.to_vec()))
    }

    async fn read(&mut self) -> Result<(), EsphomeError> {
        match self.stream.read_buf(&mut self.received).await {
            Ok(1..) => Ok(()),
            _ => Err(EsphomeError::Closed),
        }
    }

    /// Un message en clair, s'il est complet.
    fn plain(&mut self) -> Result<Option<Message>, EsphomeError> {
        match self.received.first() {
            None => return Ok(None),
            Some(&PLAIN) => {}
            Some(&ENCRYPTED) => return Err(EsphomeError::NeedsKey),
            Some(_) => return Err(EsphomeError::NotEsphome),
        }
        let read = varint(&self.received[1..]).and_then(|(length, rest)| Some((length, varint(rest)?)));
        let Some((length, (kind, rest))) = read else {
            // Deux entiers tiennent toujours dans vingt octets.
            return if self.received.len() > 21 { Err(EsphomeError::NotEsphome) } else { Ok(None) };
        };
        let kind = u32::try_from(kind).map_err(|_| EsphomeError::NotEsphome)?;
        let length = usize::try_from(length).ok().filter(|length| *length <= MAX_MESSAGE);
        let length = length.ok_or(EsphomeError::NotEsphome)?;
        let Some(payload) = rest.get(..length) else { return Ok(None) };
        let message = (kind, payload.to_vec());
        let used = self.received.len() - rest.len() + length;
        self.received.drain(..used);
        Ok(Some(message))
    }

    /// Le contenu d'une trame chiffrée. Peut être abandonné sans rien perdre.
    async fn frame(&mut self) -> Result<Vec<u8>, EsphomeError> {
        loop {
            match self.received.first() {
                Some(&PLAIN) => return Err(EsphomeError::NeedsKey),
                Some(&ENCRYPTED) | None => {}
                Some(_) => return Err(EsphomeError::NotEsphome),
            }
            if let [_, high, low, rest @ ..] = &self.received[..] {
                let length = usize::from(u16::from_be_bytes([*high, *low]));
                if let Some(content) = rest.get(..length) {
                    let content = content.to_vec();
                    self.received.drain(..3 + length);
                    return Ok(content);
                }
            }
            self.read().await?;
        }
    }

    async fn leave(&mut self) {
        let _ = self.send(session::goodbye()).await;
    }
}

/// Une trame chiffrée. Le contenu tient toujours dans deux octets de longueur.
fn framed(content: &[u8]) -> Vec<u8> {
    let length = u16::try_from(content.len()).unwrap_or(u16::MAX);
    [&[ENCRYPTED], &length.to_be_bytes()[..], content].concat()
}

/// Joint l'appareil et apprend qui il est.
pub(crate) async fn greeted(board: &EsphomeBoard) -> Result<(Channel, EsphomeIdentity), EsphomeError> {
    let greeting = async {
        let mut channel = Channel::open(board).await?;
        for message in [session::hello(), session::login(), session::who_are_you()] {
            channel.send(message).await?;
        }
        loop {
            let (kind, payload) = channel.next().await?;
            match kind {
                session::HELLO_ANSWER if !session::speaks_our_language(&payload) => {
                    return Err(EsphomeError::NotEsphome);
                }
                session::LOGIN_ANSWER if session::wants_password(&payload) => return Err(EsphomeError::WantsPassword),
                session::IDENTITY => {
                    let (address, name) = session::identity(&payload).ok_or(EsphomeError::NotEsphome)?;
                    return Ok((channel, EsphomeIdentity { address, name }));
                }
                _ => {
                    if let Upkeep::Reply(reply) | Upkeep::Leave(reply) = session::upkeep(kind) {
                        channel.send(reply).await?;
                    }
                }
            }
        }
    };
    // Rien n'arrive quand un appareil attend un chiffrement qu'on ne propose pas.
    timeout(RESOLVE * 2 + GREET, greeting).await.unwrap_or(Err(EsphomeError::Unreachable))
}

/// Une tâche arrêtée avec cette valeur.
pub(crate) struct Task(pub(crate) JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Où écrire à chaque appareil.
#[derive(Default)]
struct Lines(Mutex<BTreeMap<String, mpsc::Sender<Message>>>);

impl Lines {
    fn all(&self) -> MutexGuard<'_, BTreeMap<String, mpsc::Sender<Message>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Les connexions d'une extension. Elles se ferment quand cette valeur disparaît.
pub(crate) struct Connection {
    lines: Arc<Lines>,
    /// Les appareils joints, tels que l'extension les connaît.
    online: BTreeSet<String>,
    _task: Task,
}

impl Connection {
    /// Joint tous les appareils, et suit leur liste.
    pub(crate) fn open(boards: watch::Receiver<EsphomeBoards>, events: mpsc::Sender<types::Event>) -> Self {
        let lines = Arc::new(Lines::default());
        let task = Task(tokio::spawn(follow(boards, events, Arc::clone(&lines))));
        Self { lines, online: BTreeSet::new(), _task: task }
    }

    /// Retient l'état annoncé à l'extension.
    pub(crate) fn seen(&mut self, event: &types::Event) {
        match event {
            types::Event::EsphomeBoards(boards) => self.online.retain(|board| boards.contains(board)),
            types::Event::Esphome(link) if link.online => drop(self.online.insert(link.board.clone())),
            types::Event::Esphome(link) => drop(self.online.remove(&link.board)),
            _ => {}
        }
    }

    pub(crate) fn is_online(&self, board: &str) -> bool {
        self.online.contains(board)
    }

    pub(crate) fn send(&self, board: &str, message: Message) -> bool {
        self.lines.all().get(board).is_some_and(|line| line.try_send(message).is_ok())
    }
}

/// Garde une tâche par appareil de la liste.
async fn follow(mut boards: watch::Receiver<EsphomeBoards>, events: mpsc::Sender<types::Event>, lines: Arc<Lines>) {
    let mut running: BTreeMap<String, (EsphomeBoard, Task)> = BTreeMap::new();
    let mut told: Option<Vec<String>> = None;
    loop {
        let wanted = EsphomeBoards::clone(&boards.borrow_and_update());
        let changed = |address: &String, (board, _): &mut (EsphomeBoard, Task)| wanted.get(address) != Some(board);
        let old: Vec<_> = running.extract_if(.., changed).collect();
        for (address, (_, mut task)) in old {
            // Rien de l'ancienne connexion ne doit arriver après la suite.
            task.0.abort();
            let _ = (&mut task.0).await;
            lines.all().remove(&address);
            if wanted.contains_key(&address) && !tell(&events, &address, false).await {
                return;
            }
        }
        let addresses: Vec<_> = wanted.keys().cloned().collect();
        if told.as_ref() != Some(&addresses) {
            if events.send(types::Event::EsphomeBoards(addresses.clone())).await.is_err() {
                return;
            }
            told = Some(addresses);
        }
        for (address, board) in &*wanted {
            running.entry(address.clone()).or_insert_with(|| {
                let (line, outgoing) = mpsc::channel(OUTGOING);
                lines.all().insert(address.clone(), line);
                let listening = listen(address.clone(), board.clone(), events.clone(), outgoing);
                (board.clone(), Task(tokio::spawn(listening)))
            });
        }
        if boards.changed().await.is_err() {
            // La liste ne changera plus, mais les connexions restent.
            std::future::pending::<()>().await;
        }
    }
}

async fn tell(events: &mpsc::Sender<types::Event>, board: &str, online: bool) -> bool {
    let link = types::EsphomeLink { board: board.to_owned(), online };
    events.send(types::Event::Esphome(link)).await.is_ok()
}

/// Garde la connexion d'un appareil, et recommence aussi longtemps qu'il le faut.
async fn listen(
    address: String,
    board: EsphomeBoard,
    events: mpsc::Sender<types::Event>,
    mut outgoing: mpsc::Receiver<Message>,
) {
    let mut retry = FIRST_RETRY;
    let mut last = None;
    loop {
        // Un message d'avant la coupure n'a plus de sens.
        while outgoing.try_recv().is_ok() {}
        let reason = match greeted(&board).await {
            Ok((channel, identity)) if identity.address == address => {
                tracing::info!(extension = "esphome", appareil = address, "appareil ESPHome joint");
                retry = FIRST_RETRY;
                last = None;
                if !tell(&events, &address, true).await {
                    return;
                }
                let named = |(kind, payload): Message| {
                    types::Event::EsphomeMessage(types::EsphomeMessage { board: address.clone(), kind, payload })
                };
                let reason = exchange(channel, &events, named, &mut outgoing).await;
                if !tell(&events, &address, false).await {
                    return;
                }
                reason
            }
            Ok(_) => EsphomeError::Another,
            Err(error) => error,
        };
        // Un appareil débranché ne remplit pas le journal.
        if last.replace(reason) != Some(reason) {
            tracing::warn!(extension = "esphome", appareil = address, %reason, "appareil ESPHome injoignable, les essais continuent");
        }
        sleep(retry).await;
        retry = (retry * 2).min(LONGEST_RETRY);
    }
}

/// Échange des messages jusqu'à la coupure, et rend sa raison. Une extension
/// lente ralentit la lecture au lieu de perdre un message.
pub(crate) async fn exchange<E: Send>(
    mut channel: Channel,
    events: &mpsc::Sender<E>,
    named: impl Fn(Message) -> E + Send,
    outgoing: &mut mpsc::Receiver<Message>,
) -> EsphomeError {
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.reset();
    let mut heard = Instant::now();
    loop {
        let sent = tokio::select! {
            message = channel.next() => {
                let (kind, payload) = match message {
                    Ok(message) => message,
                    Err(error) => return error,
                };
                let reply = match session::upkeep(kind) {
                    Upkeep::Pass => {
                        if events.send(named((kind, payload))).await.is_err() {
                            return EsphomeError::Closed;
                        }
                        None
                    }
                    Upkeep::Alive => None,
                    Upkeep::Reply(reply) => Some(reply),
                    Upkeep::Leave(reply) => {
                        let _ = channel.send(reply).await;
                        return EsphomeError::Closed;
                    }
                };
                heard = Instant::now();
                match reply {
                    Some(reply) => channel.send(reply).await,
                    None => Ok(()),
                }
            }
            message = outgoing.recv() => match message {
                Some(message) => channel.send(message).await,
                None => return EsphomeError::Closed,
            },
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE {
                    return EsphomeError::Unreachable;
                }
                channel.send(session::ping()).await
            }
        };
        if let Err(error) = sent {
            return error;
        }
    }
}

#[cfg(test)]
mod tests {
    use genkano_esphome::wire::Writer;
    use tokio::net::TcpListener;

    use super::*;

    const MAC: &str = "7c:9e:bd:00:11:22";
    const KEY: &str = "cnVzdHktaG9tZS1lc3NhaS1lY3Jhbi1jbGUtMzJvY3Q=";

    fn key(written: &str) -> Option<EsphomeKey> {
        Some(written.parse().unwrap())
    }

    /// Un faux appareil, qui accueille chaque connexion l'une après l'autre.
    async fn device(own: Option<EsphomeKey>, mac: &'static str) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut channel = Channel { stream, received: Vec::new(), cipher: None };
                if let Some(own) = &own
                    && accept(&mut channel, own).await.is_err()
                {
                    continue;
                }
                while let Ok((kind, payload)) = channel.next().await {
                    let hello = Writer::default().number(1, 1_u32).number(2, 14_u32);
                    let info = Writer::default().text(2, "ecran").text(3, mac);
                    let answer = match kind {
                        1 => (2, hello.done()),
                        7 => (8, Vec::new()),
                        9 => (10, info.done()),
                        3 | 8 => continue,
                        5 => break,
                        // Tout le reste revient tel quel.
                        _ => (kind, payload),
                    };
                    channel.send(answer).await.unwrap();
                }
            }
        });
        (port, serving)
    }

    /// L'autre côté du chiffrement, comme dans un appareil.
    async fn accept(channel: &mut Channel, own: &EsphomeKey) -> Result<(), EsphomeError> {
        let hello = channel.frame().await;
        if hello == Err(EsphomeError::NeedsKey) {
            let refusal = framed(b"\0Bad indicator byte");
            channel.write(&refusal).await?;
            return Err(EsphomeError::NeedsKey);
        }
        channel.write(&framed(b"\x01ecran\0")).await?;
        let first = channel.frame().await?;
        let builder = Builder::new(PATTERN.parse().unwrap()).prologue(PROLOGUE).unwrap().psk(0, &own.0).unwrap();
        let mut handshake = builder.build_responder().unwrap();
        let mut answer = [0; 129];
        if handshake.read_message(&first[1..], &mut answer).is_err() {
            channel.write(&framed(b"\x01Handshake MAC failure")).await?;
            return Err(EsphomeError::WrongKey);
        }
        let length = handshake.write_message(&[], &mut answer[1..]).unwrap();
        answer[0] = 0;
        channel.write(&framed(&answer[..=length])).await?;
        channel.cipher = Some(Box::new(handshake.into_transport_mode().unwrap()));
        Ok(())
    }

    fn board(port: u16, key: Option<EsphomeKey>) -> EsphomeBoard {
        EsphomeBoard { host: "127.0.0.1".into(), port, key }
    }

    #[test]
    fn a_key_is_read_and_never_written() {
        let read = key(KEY).unwrap();
        assert_eq!(read.written(), KEY);
        assert_eq!(format!("{read:?}"), "EsphomeKey(…)");
        for wrong in ["", "mot de passe", "YWJj", &KEY[1..]] {
            assert!(wrong.parse::<EsphomeKey>().is_err(), "{wrong}");
        }
        assert_eq!(spelled("7C9EBD001122").as_deref(), Some(MAC));
        assert_eq!(spelled("7c9ebd00112é"), None);
    }

    #[tokio::test]
    async fn a_device_says_who_it_is() {
        let other = "YXV0cmUtY2xlLWQtZXNzYWktZGUtMzItb2N0ZXRzISE=";
        let known = Ok(EsphomeIdentity { address: MAC.into(), name: "ecran".into() });
        let (port, _device) = device(None, MAC).await;
        assert_eq!(esphome_identity(&board(port, None)).await, known);
        assert_eq!(esphome_identity(&board(port, key(KEY))).await, Err(EsphomeError::NotEncrypted));
        let (port, _device) = device(key(KEY), MAC).await;
        assert_eq!(esphome_identity(&board(port, key(KEY))).await, known);
        assert_eq!(esphome_identity(&board(port, None)).await, Err(EsphomeError::NeedsKey));
        assert_eq!(esphome_identity(&board(port, key(other))).await, Err(EsphomeError::WrongKey));
        let (port, _device) = device(None, "pas une adresse").await;
        assert_eq!(esphome_identity(&board(port, None)).await, Err(EsphomeError::NotEsphome));
        assert_eq!(esphome_identity(&board(1, None)).await, Err(EsphomeError::Unreachable));
    }

    #[tokio::test]
    async fn something_else_is_refused() {
        for answer in [&b"HTTP/1.1 400 Bad Request\r\n\r\n"[..], &[0, 0xff, 0xff, 0xff, 0xff, 0x7f, 1], &[0xff; 64]] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream.write_all(answer).await.unwrap();
                sleep(Duration::from_secs(5)).await;
            });
            assert_eq!(esphome_identity(&board(port, None)).await, Err(EsphomeError::NotEsphome));
        }
    }

    async fn next(events: &mut mpsc::Receiver<types::Event>) -> types::Event {
        timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap()
    }

    fn is_link(event: &types::Event, wanted: bool) -> bool {
        matches!(event, types::Event::Esphome(link) if link.board == MAC && link.online == wanted)
    }

    #[tokio::test]
    async fn every_board_of_the_list_is_followed() {
        let (port, _device) = device(key(KEY), MAC).await;
        let (list, boards) = watch::channel(EsphomeBoards::default());
        let (sender, mut events) = mpsc::channel(8);
        let mut connection = Connection::open(boards, sender);
        assert!(matches!(next(&mut events).await, types::Event::EsphomeBoards(list) if list.is_empty()));

        list.send_replace(Arc::new([(MAC.to_owned(), board(port, key(KEY)))].into()));
        assert!(matches!(next(&mut events).await, types::Event::EsphomeBoards(list) if list == [MAC]));
        assert!(!connection.is_online(MAC));
        let link = next(&mut events).await;
        assert!(is_link(&link, true));
        connection.seen(&link);
        assert!(connection.is_online(MAC));
        assert!(connection.send(MAC, (33, vec![7; 30_000])) && !connection.send("autre", (33, Vec::new())));
        let types::Event::EsphomeMessage(message) = next(&mut events).await else { panic!() };
        assert_eq!((message.kind, message.payload.len()), (33, 30_000));

        // Une adresse qui change coupe l'ancienne connexion, puis joint la nouvelle.
        let (moved, _device) = device(None, MAC).await;
        list.send_replace(Arc::new([(MAC.to_owned(), board(moved, None))].into()));
        let link = next(&mut events).await;
        assert!(is_link(&link, false));
        connection.seen(&link);
        assert!(!connection.is_online(MAC));
        assert!(is_link(&next(&mut events).await, true));

        list.send_replace(EsphomeBoards::default());
        assert!(matches!(next(&mut events).await, types::Event::EsphomeBoards(list) if list.is_empty()));
        assert!(!connection.send(MAC, (33, Vec::new())));
    }

    #[tokio::test]
    async fn another_device_at_the_address_is_never_joined() {
        let (port, _device) = device(None, "7c:9e:bd:00:11:99").await;
        let (_list, boards) = watch::channel(Arc::new([(MAC.to_owned(), board(port, None))].into()));
        let (sender, mut events) = mpsc::channel(8);
        let _connection = Connection::open(boards, sender);
        assert!(matches!(next(&mut events).await, types::Event::EsphomeBoards(_)));
        assert!(timeout(Duration::from_millis(300), events.recv()).await.is_err());
    }
}
