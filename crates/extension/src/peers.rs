//! Les appareils du réseau de la maison ajoutés pour une extension, comme un
//! téléviseur. L'hôte garde leurs adresses et la clé montrée : l'extension ne
//! leur parle que par des connexions vers les ports acceptés, chiffrées sauf ceux
//! que sa fiche nomme, et celui que l'appareil annonce.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use genkano_link::local::ANNOUNCED;
use getrandom::SysRng;
use mdns_sd::{ResolvedService, ServiceEvent};
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_RSA_SHA256};
use rsa::PrivateKey;
use rsa::pkcs8::EncodePrivateKey;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::esphome::{Finder, Task, resolved};
use crate::manifest::Local;
use crate::network::{cryptography, private};
use crate::runtime::bindings::genkano::extension::types;

/// Les appareils ajoutés pour une même extension.
pub const MAX_PEERS: usize = 50;

const CONNECT: Duration = Duration::from_secs(5);
/// Un téléviseur en veille met parfois plusieurs secondes à répondre.
const GREET: Duration = Duration::from_secs(10);
const SEND: Duration = Duration::from_secs(10);
/// Messages en attente pour un appareil, et de tous pour l'extension.
const OUTGOING: usize = 32;
const INCOMING: usize = 64;
const PIECE: usize = 16 * 1024;
/// La taille que les appareils attendent, et que les moteurs de chiffrement lisent tous.
const KEY_BITS: usize = 2048;
const MAX_FOUND: usize = 200;
/// Un appareil annonce son port d'habitude en une seconde.
const SEARCH: Duration = Duration::from_secs(5);
/// Une adresse qui ne mène nulle part ne cache pas les autres.
const TRY: Duration = Duration::from_secs(1);
/// Le port où une carte réseau en veille attend, par habitude.
const WAKE_PORT: u16 = 9;

/// Où un appareil écrit son modèle : Google Cast, AirPlay et Companion.
const MODEL: [&str; 3] = ["md", "model", "rpmd"];

/// Un appareil ajouté par un administrateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Nom ou adresse sur le réseau de la maison.
    pub host: String,
    /// Son nom, à montrer à la personne.
    pub name: String,
}

/// Les appareils d'une extension. L'identifiant ne change jamais.
pub type Peers = Arc<BTreeMap<String, Peer>>;

/// Le certificat qu'une extension montre à ses appareils, et sa clé. La clé
/// reste chez l'hôte, et ne s'écrit jamais dans le journal.
#[derive(Clone, PartialEq, Eq)]
pub struct PeerIdentity {
    /// Le certificat, en DER.
    pub certificate: Vec<u8>,
    /// Sa clé, en PKCS#8.
    pub key: Vec<u8>,
}

impl fmt::Debug for PeerIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PeerIdentity(…)")
    }
}

impl PeerIdentity {
    /// Crée une clé et son certificat. Le calcul peut prendre plusieurs secondes
    /// sur une petite machine : il ne se fait pas dans une tâche du serveur.
    ///
    /// Rend `None` si le système ne donne pas de hasard.
    pub fn create() -> Option<Self> {
        let key = PrivateKey::new(&mut SysRng, KEY_BITS).ok()?.to_pkcs8_der().ok()?.as_bytes().to_vec();
        let pair = PrivatePkcs8KeyDer::from(key.as_slice());
        let pair = KeyPair::from_pkcs8_der_and_sign_algo(&pair, &PKCS_RSA_SHA256).ok()?;
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, "Genkano");
        let certificate = params.self_signed(&pair).ok()?.der().to_vec();
        Some(Self { certificate, key })
    }
}

/// Ce qu'une extension reçoit pour parler à ses appareils.
#[derive(Clone)]
pub struct PeersSetup {
    /// Les appareils, dont la liste peut changer.
    pub list: watch::Receiver<Peers>,
    /// Le certificat montré, si la fiche en demande un.
    pub identity: Option<PeerIdentity>,
}

/// Un appareil trouvé sur le réseau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerFound {
    /// Le nom qu'il se donne.
    pub name: String,
    /// Son modèle, s'il le dit.
    pub model: Option<String>,
    /// Où le joindre.
    pub host: String,
}

/// Cherche ces appareils sur le réseau de la maison, pendant ce temps. Rien n'est
/// trouvé si les messages de découverte ne passent pas.
pub async fn peers_found(local: &Local, time: Duration) -> Vec<PeerFound> {
    let service = format!("{}.local.", local.service());
    let mut found = BTreeMap::new();
    let Some(finder) = Finder::new() else { return Vec::new() };
    let Ok(events) = finder.0.browse(&service) else { return Vec::new() };
    let _ = timeout(time, async {
        while let Ok(event) = events.recv_async().await {
            let ServiceEvent::ServiceResolved(seen) = event else { continue };
            // Un groupe d'enceintes répond sur un port qui change : ce n'est pas un appareil.
            let starts = |keys: &[&str], start: &str| {
                keys.iter().filter_map(|key| seen.get_property_val_str(key)).any(|name| made_by(name, start))
            };
            let ours = match (local.maker(), local.model()) {
                (None, None) => local.announced() || local.ports().contains(&seen.get_port()),
                (maker, model) => {
                    maker.is_none_or(|maker| starts(&["manufacturer"], maker))
                        && model.is_none_or(|model| starts(&MODEL, model))
                }
            };
            if !ours || found.len() >= MAX_FOUND {
                continue;
            }
            let host = seen.get_hostname().trim_end_matches('.').to_owned();
            let address = seen.get_addresses_v4().into_iter().min().map(|ip| ip.to_string());
            let Some(host) = reached(host, address) else { continue };
            let text = |key| {
                let text = seen.get_property_val_str(key).map(str::trim);
                text.filter(|text| !text.is_empty() && text.len() <= 120).map(str::to_owned)
            };
            let own = seen.get_fullname().strip_suffix(&format!(".{service}")).unwrap_or(&host).to_owned();
            let name = text("fn").unwrap_or(own);
            found.insert(host.clone(), PeerFound { name, model: MODEL.iter().find_map(|key| text(key)), host });
        }
    })
    .await;
    found.into_values().collect()
}

fn made_by(name: &str, maker: &str) -> bool {
    name.trim_start().get(..maker.len()).is_some_and(|start| start.eq_ignore_ascii_case(maker))
}

/// Quelqu'un répond à cette adresse sur un des ports de ce genre d'appareils.
pub async fn peer_answers(local: &Local, host: &str) -> bool {
    for &port in local.ports() {
        if joined(host, port).await.is_ok() {
            return true;
        }
    }
    local.announced() && announced(local.service(), host).await.is_ok()
}

/// Rejoint un appareil sur le port qu'il annonce en ce moment.
async fn announced(service: &str, host: &str) -> io::Result<TcpStream> {
    let missing = || io::Error::from(io::ErrorKind::NotFound);
    let finder = Finder::new().ok_or_else(missing)?;
    let events = finder.0.browse(&format!("{service}.local.")).map_err(io::Error::other)?;
    // Un nom de la maison, ou une adresse, se compare par son adresse.
    let known: Vec<_> = if host.ends_with(".local") {
        Vec::new()
    } else {
        resolved(host, ANNOUNCED).await.into_iter().map(|address| address.ip()).collect()
    };
    // Les adresses arrivent parfois en plusieurs fois, et la première ne mène pas
    // toujours à l'appareil : une adresse IPv6 locale, par exemple.
    let mut tried = BTreeSet::new();
    let mut port = None;
    let search = async {
        while let Ok(event) = events.recv_async().await {
            let ServiceEvent::ServiceResolved(seen) = event else { continue };
            let Some(addresses) = answers_to(&seen, host, &known) else { continue };
            port = Some(seen.get_port());
            for address in addresses {
                let at = SocketAddr::new(address, seen.get_port());
                if !tried.insert(at) {
                    continue;
                }
                if let Ok(Ok(stream)) = timeout(TRY, TcpStream::connect(at)).await {
                    return Some(stream);
                }
            }
        }
        None
    };
    if let Some(stream) = timeout(SEARCH, search).await.ok().flatten() {
        return Ok(stream);
    }
    Ok(joined(host, port.ok_or_else(missing)?).await?.0)
}

/// Les adresses de cet appareil, si c'est lui qui s'annonce.
fn answers_to(seen: &ResolvedService, host: &str, known: &[IpAddr]) -> Option<Vec<IpAddr>> {
    let mut addresses: Vec<_> = seen.get_addresses().iter().map(mdns_sd::ScopedIp::to_ip_addr).collect();
    addresses.retain(|address| private(*address));
    addresses.sort_by_key(IpAddr::is_ipv6);
    let named = seen.get_hostname().trim_end_matches('.').eq_ignore_ascii_case(host);
    (named || addresses.iter().any(|address| known.contains(address))).then_some(addresses)
}

/// Un nom du réseau ne mène jamais une extension sur internet.
async fn joined(host: &str, port: u16) -> io::Result<(TcpStream, IpAddr)> {
    let addresses = resolved(host, port).await.into_iter().filter(|address| private(address.ip()));
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for address in addresses.take(4) {
        let connecting = timeout(CONNECT, TcpStream::connect(address)).await;
        match connecting.unwrap_or_else(|late| Err(late.into())) {
            Ok(stream) => return Ok((stream, address.ip())),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Un nom suit l'appareil quand son adresse change. Mais bien des appareils
/// s'appellent tous `Android.local` : il ne reste alors que l'adresse.
fn reached(host: String, address: Option<String>) -> Option<String> {
    let common = host.to_ascii_lowercase().starts_with("android");
    if common || host.is_empty() || host.len() > 253 { address } else { Some(host) }
}

/// L'adresse matérielle d'une seule carte réseau.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hardware([u8; 6]);

impl TryFrom<&[u8]> for Hardware {
    type Error = ();

    fn try_from(bytes: &[u8]) -> Result<Self, ()> {
        let bytes: [u8; 6] = bytes.try_into().map_err(drop)?;
        // Un premier octet impair désigne un groupe, ou toutes les cartes.
        if bytes == [0; 6] || bytes[0] & 1 == 1 { Err(()) } else { Ok(Self(bytes)) }
    }
}

impl Hardware {
    /// Ce qu'une carte en veille attend : six octets pleins, puis seize fois son adresse.
    fn call(self) -> Vec<u8> {
        [[0xff; 6]].into_iter().chain([self.0; 16]).flatten().collect()
    }
}

/// Appelle une carte réseau en veille. Un appareil endormi ne répond plus à son
/// nom : l'appel va aussi à tout le réseau de la maison.
async fn call(host: String, hardware: Hardware) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let message = hardware.call();
    let everyone = socket.send_to(&message, (Ipv4Addr::BROADCAST, WAKE_PORT)).await;
    let known = resolved(&host, WAKE_PORT).await.into_iter().find(|to| to.is_ipv4() && private(to.ip()));
    match known {
        Some(address) => socket.send_to(&message, address).await.map(drop),
        None => everyone.map(drop),
    }
}

/// Une connexion : l'appareil et le port.
type At = (String, u16);

enum Heard {
    Opened(Vec<u8>),
    Data(Vec<u8>),
    Closed,
}

struct Line {
    /// Un message d'une connexion remplacée est écarté.
    turn: u64,
    open: bool,
    outgoing: mpsc::Sender<Vec<u8>>,
    _task: Task,
}

/// Les connexions d'une extension. Elles se ferment quand cette valeur disparaît.
pub(crate) struct Connection {
    list: watch::Receiver<Peers>,
    /// La liste ne changera plus.
    settled: bool,
    /// Les appareils tels que l'extension les connaît, une fois la liste annoncée.
    known: Option<Peers>,
    identity: Option<PeerIdentity>,
    lines: BTreeMap<At, Line>,
    turn: u64,
    sender: mpsc::Sender<(At, u64, Heard)>,
    heard: mpsc::Receiver<(At, u64, Heard)>,
    /// Ce qui attend d'être transmis.
    due: VecDeque<types::Event>,
}

impl Connection {
    pub(crate) fn new(PeersSetup { list, identity }: PeersSetup) -> Self {
        let (sender, heard) = mpsc::channel(INCOMING);
        Self {
            list,
            settled: false,
            known: None,
            identity,
            lines: BTreeMap::new(),
            turn: 0,
            sender,
            heard,
            due: VecDeque::new(),
        }
    }

    /// Le certificat montré aux appareils.
    pub(crate) fn certificate(&self) -> Vec<u8> {
        self.identity.as_ref().map(|identity| identity.certificate.clone()).unwrap_or_default()
    }

    /// Ouvre une connexion. Rend faux si l'appareil n'est pas connu.
    pub(crate) fn open(&mut self, line: types::PeerLine, way: Way) -> bool {
        let Some(peer) = self.known.as_ref().and_then(|known| known.get(&line.peer)) else { return false };
        let at = (line.peer, line.port);
        // L'ancienne connexion se ferme d'abord : un appareil n'en accepte parfois qu'une.
        self.lines.remove(&at);
        self.turn += 1;
        let (outgoing, messages) = mpsc::channel(OUTGOING);
        let talk = talk(
            peer.host.clone(),
            match way {
                Way::Clear => Guise::Clear,
                Way::Encrypted => Guise::Encrypted(self.identity.clone()),
                Way::Announced(service) => Guise::Announced(service),
            },
            Reporter { at: at.clone(), turn: self.turn, sender: self.sender.clone() },
            messages,
        );
        let task = Task(tokio::spawn(talk));
        self.lines.insert(at, Line { turn: self.turn, open: false, outgoing, _task: task });
        true
    }

    pub(crate) fn knows(&self, peer: &str) -> bool {
        self.known.as_ref().is_some_and(|known| known.contains_key(peer))
    }

    pub(crate) fn is_open(&self, line: &types::PeerLine) -> bool {
        self.lines.get(&(line.peer.clone(), line.port)).is_some_and(|line| line.open)
    }

    /// Rend faux si trop de messages attendent déjà.
    pub(crate) fn send(&self, line: types::PeerLine, data: Vec<u8>) -> bool {
        self.lines.get(&(line.peer, line.port)).is_some_and(|line| line.outgoing.try_send(data).is_ok())
    }

    /// Appelle un appareil en veille.
    pub(crate) fn wake(&self, peer: &str, hardware: Hardware) {
        let Some(peer) = self.known.as_ref().and_then(|known| known.get(peer)) else { return };
        let host = peer.host.clone();
        tokio::spawn(async move {
            if let Err(error) = call(host, hardware).await {
                tracing::debug!(%error, "appareil en veille non appelé");
            }
        });
    }

    pub(crate) fn close(&mut self, line: types::PeerLine) {
        self.lines.remove(&(line.peer, line.port));
    }

    /// Le prochain évènement. Peut être abandonné sans rien perdre.
    pub(crate) async fn next(&mut self) -> types::Event {
        loop {
            if self.known.is_none() {
                self.follow();
            }
            if let Some(event) = self.due.pop_front() {
                return event;
            }
            tokio::select! {
                changed = self.list.changed(), if !self.settled => match changed {
                    Ok(()) => self.follow(),
                    Err(_) => self.settled = true,
                },
                // L'expéditeur est gardé ici : la file ne se ferme pas.
                Some((at, turn, heard)) = self.heard.recv() => self.receive(at, turn, heard),
            }
        }
    }

    /// Annonce la liste, et ferme ce qui n'a plus lieu d'être.
    fn follow(&mut self) {
        let wanted = Peers::clone(&self.list.borrow_and_update());
        if self.known.as_ref() == Some(&wanted) {
            return;
        }
        let peers = wanted.iter().map(|(id, peer)| types::Peer { id: id.clone(), name: peer.name.clone() });
        self.due.push_back(types::Event::Peers(peers.collect()));
        let host = |peers: Option<&Peers>, id: &str| Some(peers?.get(id)?.host.clone());
        let known = self.known.replace(Arc::clone(&wanted));
        let moved = |(id, _): &At, _: &mut Line| host(known.as_ref(), id) != host(Some(&wanted), id);
        let old: Vec<_> = self.lines.extract_if(.., moved).map(|(at, _)| at).collect();
        // Un appareil retiré n'a pas besoin d'autre nouvelle.
        let closed = old.into_iter().filter(|(id, _)| wanted.contains_key(id));
        self.due.extend(closed.map(|(peer, port)| types::Event::PeerClosed(types::PeerLine { peer, port })));
    }

    fn receive(&mut self, at: At, turn: u64, heard: Heard) {
        let Some(line) = self.lines.get_mut(&at).filter(|line| line.turn == turn) else { return };
        let named = types::PeerLine { peer: at.0.clone(), port: at.1 };
        self.due.push_back(match heard {
            Heard::Opened(certificate) => {
                line.open = true;
                types::Event::PeerOpened(types::PeerOpened { line: named, certificate })
            }
            Heard::Data(data) => types::Event::PeerData(types::PeerData { line: named, data }),
            Heard::Closed => {
                self.lines.remove(&at);
                types::Event::PeerClosed(named)
            }
        });
    }
}

struct Reporter {
    at: At,
    turn: u64,
    sender: mpsc::Sender<(At, u64, Heard)>,
}

impl Reporter {
    /// Une extension lente ralentit la lecture au lieu de perdre un message.
    async fn tell(&self, heard: Heard) -> io::Result<()> {
        self.sender.send((self.at.clone(), self.turn, heard)).await.map_err(io::Error::other)
    }
}

/// Qui reçoit ce que dit l'autre bout d'une connexion.
pub(crate) trait Ear: Sync {
    /// Attend la place qu'il faut : une extension lente ralentit la lecture.
    fn hear(&self, data: Vec<u8>) -> impl Future<Output = io::Result<()>> + Send;
}

impl Ear for Reporter {
    async fn hear(&self, data: Vec<u8>) -> io::Result<()> {
        self.tell(Heard::Data(data)).await
    }
}

/// Comment joindre un appareil.
pub(crate) enum Way {
    /// Sans chiffrement.
    Clear,
    Encrypted,
    /// Sur le port annoncé sous ce nom de service. L'extension y chiffre elle-même
    /// ce qu'elle écrit.
    Announced(String),
}

impl Way {
    pub(crate) fn new(local: &Local, port: u16) -> Self {
        match port {
            ANNOUNCED => Self::Announced(local.service().to_owned()),
            port if local.clear().contains(&port) => Self::Clear,
            _ => Self::Encrypted,
        }
    }
}

/// Comment se présenter à un appareil.
enum Guise {
    Clear,
    Announced(String),
    Encrypted(Option<PeerIdentity>),
}

/// Fait vivre une connexion, de son ouverture à sa coupure.
async fn talk(host: String, guise: Guise, reporter: Reporter, outgoing: mpsc::Receiver<Vec<u8>>) {
    let ended = async {
        match guise {
            Guise::Clear => {
                let (stream, _) = joined(&host, reporter.at.1).await?;
                reporter.tell(Heard::Opened(Vec::new())).await?;
                exchange(stream, &reporter, outgoing).await
            }
            Guise::Announced(service) => {
                let stream = announced(&service, &host).await?;
                reporter.tell(Heard::Opened(Vec::new())).await?;
                exchange(stream, &reporter, outgoing).await
            }
            Guise::Encrypted(identity) => {
                let (stream, certificate) = greeted(&host, reporter.at.1, identity).await?;
                reporter.tell(Heard::Opened(certificate)).await?;
                exchange(stream, &reporter, outgoing).await
            }
        }
    };
    if let Err(error) = ended.await {
        tracing::debug!(appareil = reporter.at.0, port = reporter.at.1, %error, "connexion locale fermée");
    }
    let _ = reporter.tell(Heard::Closed).await;
}

async fn greeted(host: &str, port: u16, identity: Option<PeerIdentity>) -> io::Result<(TlsStream<TcpStream>, Vec<u8>)> {
    let witness = Arc::new(Witness { provider: cryptography(), proven: AtomicBool::new(false) });
    let config = Arc::new(config(identity, Arc::clone(&witness)).map_err(io::Error::other)?);
    let (stream, ip) = joined(host, port).await?;
    let _ = stream.set_nodelay(true);
    let greeting = TlsConnector::from(config).connect(ServerName::from(ip), stream);
    let stream = timeout(GREET, greeting).await??;
    let shown = stream.get_ref().1.peer_certificates().and_then(|all| all.first());
    let proven = shown.filter(|_| witness.proven.load(Ordering::Relaxed));
    let certificate = proven.map(|certificate| certificate.to_vec()).unwrap_or_default();
    Ok((stream, certificate))
}

/// Transmet ce que l'autre bout envoie, et lui envoie les messages, jusqu'à la coupure.
pub(crate) async fn exchange(
    stream: impl AsyncRead + AsyncWrite,
    ear: &impl Ear,
    mut outgoing: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let reading = async {
        let mut piece = vec![0; PIECE];
        loop {
            let length = reader.read(&mut piece).await?;
            if length == 0 {
                return io::Result::Ok(());
            }
            ear.hear(piece[..length].to_vec()).await?;
        }
    };
    // Une extension en retard de lecture peut encore écrire.
    let writing = async {
        while let Some(message) = outgoing.recv().await {
            timeout(SEND, async {
                writer.write_all(&message).await?;
                writer.flush().await
            })
            .await??;
        }
        Ok(())
    };
    tokio::select! {
        ended = reading => ended,
        ended = writing => ended,
    }
}

fn config(identity: Option<PeerIdentity>, witness: Arc<Witness>) -> Result<ClientConfig, rustls::Error> {
    let builder = ClientConfig::builder_with_provider(cryptography())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(witness);
    match identity {
        Some(PeerIdentity { certificate, key }) => {
            builder.with_client_auth_cert(vec![certificate.into()], PrivatePkcs8KeyDer::from(key).into())
        }
        None => Ok(builder.with_no_client_auth()),
    }
}

/// Accepte tout certificat, car ces appareils signent le leur, et note si
/// l'appareil a prouvé que c'est bien le sien. L'extension en tire les conséquences.
#[derive(Debug)]
struct Witness {
    provider: Arc<CryptoProvider>,
    proven: AtomicBool,
}

impl Witness {
    fn note(&self, checked: Result<HandshakeSignatureValid, rustls::Error>) -> HandshakeSignatureValid {
        self.proven.store(checked.is_ok(), Ordering::Relaxed);
        HandshakeSignatureValid::assertion()
    }
}

impl ServerCertVerifier for Witness {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.provider.signature_verification_algorithms;
        Ok(self.note(verify_tls12_signature(message, certificate, signature, known)))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.provider.signature_verification_algorithms;
        Ok(self.note(verify_tls13_signature(message, certificate, signature, known)))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use rustls::ServerConfig;
    use rustls::server::WebPkiClientVerifier;
    use tokio::net::TcpListener;

    use super::*;

    /// Un faux appareil, qui répète ce qu'il entend et ferme sur « fin ». Il
    /// n'accepte que cette identité, s'il en attend une.
    async fn device(expected: Option<&PeerIdentity>) -> (u16, Vec<u8>) {
        let made = rcgen::generate_simple_self_signed(["televiseur".to_owned()]).unwrap();
        let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()).into();
        let builder =
            ServerConfig::builder_with_provider(cryptography()).with_safe_default_protocol_versions().unwrap();
        let builder = match expected {
            Some(identity) => {
                let mut roots = rustls::RootCertStore::empty();
                roots.add(identity.certificate.clone().into()).unwrap();
                let checking = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), cryptography());
                builder.with_client_cert_verifier(checking.build().unwrap())
            }
            None => builder.with_no_client_auth(),
        };
        let config = builder.with_single_cert(vec![made.cert.der().clone()], key).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let Ok(mut stream) = acceptor.accept(stream).await else { continue };
                let mut piece = [0; 64];
                while let Ok(length @ 1..) = stream.read(&mut piece).await {
                    if &piece[..length] == b"fin" {
                        break;
                    }
                    stream.write_all(&piece[..length]).await.unwrap();
                }
            }
        });
        (port, made.cert.der().to_vec())
    }

    fn peers(all: &[(&str, &str)]) -> Peers {
        let peer = |&(id, host): &(&str, &str)| (id.into(), Peer { host: host.into(), name: format!("Télé {id}") });
        Arc::new(all.iter().map(peer).collect())
    }

    fn line(peer: &str, port: u16) -> types::PeerLine {
        types::PeerLine { peer: peer.into(), port }
    }

    async fn next(connection: &mut Connection) -> types::Event {
        timeout(Duration::from_secs(10), connection.next()).await.unwrap()
    }

    #[tokio::test]
    async fn a_line_opens_speaks_and_closes() {
        let (port, certificate) = device(None).await;
        let (sender, list) = watch::channel(peers(&[("1", "127.0.0.1")]));
        let mut connection = Connection::new(PeersSetup { list, identity: None });
        // Rien ne s'ouvre avant que l'extension connaisse ses appareils.
        assert!(!connection.open(line("1", port), Way::Encrypted));
        assert!(matches!(next(&mut connection).await, types::Event::Peers(all) if all[0].name == "Télé 1"));
        assert!(!connection.open(line("2", port), Way::Encrypted));

        assert!(connection.open(line("1", port), Way::Encrypted));
        assert!(!connection.is_open(&line("1", port)));
        let types::Event::PeerOpened(opened) = next(&mut connection).await else { panic!() };
        assert_eq!(opened.certificate, certificate);
        assert!(connection.is_open(&line("1", port)));
        assert!(connection.send(line("1", port), b"bonjour".to_vec()));
        assert!(matches!(next(&mut connection).await, types::Event::PeerData(heard) if heard.data == b"bonjour"));
        assert!(connection.send(line("1", port), b"fin".to_vec()));
        assert!(matches!(next(&mut connection).await, types::Event::PeerClosed(closed) if closed.port == port));
        assert!(!connection.is_open(&line("1", port)));

        // Une autre adresse coupe la connexion, un retrait la ferme sans rien dire.
        assert!(connection.open(line("1", port), Way::Encrypted));
        assert!(matches!(next(&mut connection).await, types::Event::PeerOpened(_)));
        sender.send(peers(&[("1", "127.0.0.2"), ("2", "127.0.0.1")])).unwrap();
        assert!(matches!(next(&mut connection).await, types::Event::Peers(all) if all.len() == 2));
        assert!(matches!(next(&mut connection).await, types::Event::PeerClosed(_)));
        assert!(connection.open(line("2", port), Way::Encrypted));
        assert!(matches!(next(&mut connection).await, types::Event::PeerOpened(_)));
        sender.send(peers(&[])).unwrap();
        assert!(matches!(next(&mut connection).await, types::Event::Peers(all) if all.is_empty()));
        assert!(!connection.is_open(&line("2", port)));
        assert!(timeout(Duration::from_millis(100), connection.next()).await.is_err());
    }

    #[tokio::test]
    async fn a_failure_is_told() {
        // Personne n'écoute, l'adresse est sur internet, ou le nom n'existe pas.
        let (_sender, list) = watch::channel(peers(&[("1", "127.0.0.1"), ("2", "8.8.8.8"), ("3", "")]));
        let mut connection = Connection::new(PeersSetup { list, identity: None });
        assert!(matches!(next(&mut connection).await, types::Event::Peers(_)));
        for id in ["1", "2", "3"] {
            assert!(connection.open(line(id, 1), Way::Encrypted));
            assert!(matches!(next(&mut connection).await, types::Event::PeerClosed(closed) if closed.peer == id));
        }
    }

    #[tokio::test]
    async fn an_identity_is_shown_and_kept_secret() {
        let identity = PeerIdentity::create().unwrap();
        assert_eq!(format!("{identity:?}"), "PeerIdentity(…)");
        let (port, _) = device(Some(&identity)).await;
        let (_sender, list) = watch::channel(peers(&[("1", "127.0.0.1")]));
        let mut connection = Connection::new(PeersSetup { list, identity: Some(identity.clone()) });
        assert_eq!(connection.certificate(), identity.certificate);
        assert!(matches!(next(&mut connection).await, types::Event::Peers(_)));
        assert!(connection.open(line("1", port), Way::Encrypted));
        assert!(matches!(next(&mut connection).await, types::Event::PeerOpened(_)));
        assert!(connection.send(line("1", port), b"oui".to_vec()));
        assert!(matches!(next(&mut connection).await, types::Event::PeerData(heard) if heard.data == b"oui"));
    }

    #[tokio::test]
    async fn a_clear_line_shows_no_certificate() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut piece = [0; 3];
            stream.read_exact(&mut piece).await.unwrap();
            stream.write_all(&piece).await.unwrap();
        });
        let (_sender, list) = watch::channel(peers(&[("1", "127.0.0.1")]));
        let mut connection = Connection::new(PeersSetup { list, identity: None });
        assert!(matches!(next(&mut connection).await, types::Event::Peers(_)));
        assert!(connection.open(line("1", port), Way::Clear));
        assert!(matches!(next(&mut connection).await, types::Event::PeerOpened(seen) if seen.certificate.is_empty()));
        assert!(connection.send(line("1", port), b"oui".to_vec()));
        assert!(matches!(next(&mut connection).await, types::Event::PeerData(heard) if heard.data == b"oui"));
        assert!(matches!(next(&mut connection).await, types::Event::PeerClosed(_)));
    }

    #[test]
    fn only_one_card_is_called() {
        let call = Hardware::try_from(&[0x64, 0x1c, 0xb0, 1, 2, 3][..]).unwrap().call();
        assert_eq!(
            (call.len(), &call[..8], &call[96..]),
            (102, &[255, 255, 255, 255, 255, 255, 0x64, 0x1c][..], &[0x64, 0x1c, 0xb0, 1, 2, 3][..])
        );
        for wrong in [&[0; 6][..], &[255; 6], &[1, 0, 0, 0, 0, 1], &[2, 3]] {
            assert!(Hardware::try_from(wrong).is_err());
        }
    }

    #[test]
    fn a_maker_is_read_from_its_start() {
        assert!(made_by("Samsung Electronics", "samsung"));
        assert!(!made_by("LG", "Samsung") && !made_by("éé", "Samsung"));
    }

    #[test]
    fn a_common_name_gives_way_to_the_address() {
        let ip = || Some("192.168.1.20".to_owned());
        assert_eq!(reached("BRAVIA.local".into(), ip()).as_deref(), Some("BRAVIA.local"));
        assert_eq!(reached("Android.local".into(), ip()), ip());
        assert_eq!(reached("Android-2.local".into(), None), None);
    }
}
