//! Des octets vers un serveur d'Internet, pour une extension dont le service parle autre
//! chose que HTTP. L'hôte chiffre la connexion et vérifie le serveur.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;
use rustls_pki_types::{PrivateKeyDer, ServerName};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

use crate::esphome::Task;
use crate::network::{addresses, cryptography, public_roots};
use crate::peers::{Ear, exchange};
use crate::runtime::bindings::genkano::extension::{sockets, types};

const CONNECT: Duration = Duration::from_secs(10);
const MAX_OPEN: usize = 2;
/// Une chaîne de certificats, ou les autorités d'un service.
const MAX_CERTIFICATES: usize = 5;
/// Messages en attente pour un serveur, et de tous pour l'extension.
const OUTGOING: usize = 32;
const INCOMING: usize = 64;

enum Heard {
    Opened,
    Data(Vec<u8>),
    Closed,
}

struct Line {
    open: bool,
    outgoing: mpsc::Sender<Vec<u8>>,
    _task: Task,
}

/// Les connexions d'une extension. Elles se ferment quand cette valeur disparaît.
pub(crate) struct Sockets {
    lines: BTreeMap<u32, Line>,
    last: u32,
    sender: mpsc::Sender<(u32, Heard)>,
    heard: mpsc::Receiver<(u32, Heard)>,
}

impl Sockets {
    pub(crate) fn new() -> Self {
        let (sender, heard) = mpsc::channel(INCOMING);
        Self { lines: BTreeMap::new(), last: 0, sender, heard }
    }

    /// Ouvre une connexion vers un serveur permis. Rend `None` s'il y en a déjà trop.
    pub(crate) fn open(&mut self, host: String, port: u16, config: Arc<ClientConfig>) -> Option<u32> {
        if self.lines.len() >= MAX_OPEN {
            return None;
        }
        self.last = self.last.wrapping_add(1);
        let number = self.last;
        let (outgoing, messages) = mpsc::channel(OUTGOING);
        let reporter = Reporter { number, sender: self.sender.clone() };
        let task = tokio::spawn(async move {
            if let Err(error) = talk(&host, port, config, &reporter, messages).await {
                tracing::debug!(serveur = host, port, %error, "connexion d'une extension fermée");
            }
            let _ = reporter.tell(Heard::Closed).await;
        });
        self.lines.insert(number, Line { open: false, outgoing, _task: Task(task) });
        Some(number)
    }

    /// Rend faux si trop de messages attendent déjà, et `None` si la connexion n'est
    /// pas ouverte.
    pub(crate) fn send(&self, socket: u32, data: Vec<u8>) -> Option<bool> {
        let line = self.lines.get(&socket).filter(|line| line.open)?;
        Some(line.outgoing.try_send(data).is_ok())
    }

    pub(crate) fn close(&mut self, socket: u32) {
        self.lines.remove(&socket);
    }

    /// Le prochain évènement. Peut être abandonné sans rien perdre.
    pub(crate) async fn next(&mut self) -> types::Event {
        loop {
            // L'expéditeur est gardé ici : la file ne se ferme pas.
            let Some((socket, heard)) = self.heard.recv().await else { std::future::pending().await };
            // Une connexion déjà fermée par l'extension n'a plus rien à dire.
            let Some(line) = self.lines.get_mut(&socket) else { continue };
            return match heard {
                Heard::Opened => {
                    line.open = true;
                    types::Event::SocketOpened(socket)
                }
                Heard::Data(data) => types::Event::SocketData(types::SocketData { socket, data }),
                Heard::Closed => {
                    self.lines.remove(&socket);
                    types::Event::SocketClosed(socket)
                }
            };
        }
    }
}

struct Reporter {
    number: u32,
    sender: mpsc::Sender<(u32, Heard)>,
}

impl Reporter {
    async fn tell(&self, heard: Heard) -> io::Result<()> {
        self.sender.send((self.number, heard)).await.map_err(io::Error::other)
    }
}

impl Ear for Reporter {
    async fn hear(&self, data: Vec<u8>) -> io::Result<()> {
        self.tell(Heard::Data(data)).await
    }
}

/// Fait vivre une connexion, de son ouverture à sa coupure.
async fn talk(
    host: &str,
    port: u16,
    config: Arc<ClientConfig>,
    reporter: &Reporter,
    messages: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
    let connecting = async {
        let stream = TcpStream::connect(&*addresses(host, port).await?).await?;
        let _ = stream.set_nodelay(true);
        TlsConnector::from(config).connect(name, stream).await
    };
    let stream = timeout(CONNECT, connecting).await??;
    reporter.tell(Heard::Opened).await?;
    exchange(stream, reporter, messages).await
}

/// Comment se présenter au serveur et le vérifier. Rend `None` si un certificat ou la clé
/// est illisible.
pub(crate) fn config(identity: Option<sockets::Identity>, authorities: Vec<Vec<u8>>) -> Option<Arc<ClientConfig>> {
    if authorities.len() > MAX_CERTIFICATES {
        return None;
    }
    let mut roots = public_roots();
    for authority in authorities {
        roots.add(authority.into()).ok()?;
    }
    let builder = ClientConfig::builder_with_provider(cryptography())
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots);
    Some(Arc::new(match identity {
        None => builder.with_no_client_auth(),
        Some(sockets::Identity { certificates, key }) => {
            if certificates.len() > MAX_CERTIFICATES {
                return None;
            }
            let certificates = certificates.into_iter().map(Into::into).collect();
            builder.with_client_auth_cert(certificates, PrivateKeyDer::try_from(key).ok()?).ok()?
        }
    }))
}

#[cfg(test)]
mod tests {
    use rustls::server::WebPkiClientVerifier;
    use rustls::{RootCertStore, ServerConfig};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    /// Un serveur qui répète ce qu'il entend et ferme sur « fin ». Il n'accepte que le
    /// client qui montre ce certificat.
    async fn server(client: &rcgen::CertifiedKey<rcgen::KeyPair>) -> (u16, Vec<u8>) {
        let made = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(client.cert.der().clone()).unwrap();
        let checking = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), cryptography()).build().unwrap();
        let config = ServerConfig::builder_with_provider(cryptography())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(checking)
            .with_single_cert(
                vec![made.cert.der().clone()],
                PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap(),
            )
            .unwrap();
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

    async fn next(sockets: &mut Sockets) -> types::Event {
        timeout(Duration::from_secs(10), sockets.next()).await.unwrap()
    }

    #[tokio::test]
    async fn bytes_go_to_a_checked_server_only() {
        let client = rcgen::generate_simple_self_signed(["client".to_owned()]).unwrap();
        let (port, authority) = server(&client).await;
        let identity = || sockets::Identity {
            certificates: vec![client.cert.der().to_vec()],
            key: client.signing_key.serialize_der(),
        };
        let mut sockets = Sockets::new();
        let host = || "localhost".to_owned();
        // Un serveur que personne ne garantit.
        let unknown = sockets.open(host(), port, config(Some(identity()), Vec::new()).unwrap()).unwrap();
        assert_eq!(sockets.send(unknown, b"a".to_vec()), None);
        assert!(matches!(next(&mut sockets).await, types::Event::SocketClosed(number) if number == unknown));

        let trusted = || config(Some(identity()), vec![authority.clone()]).unwrap();
        let socket = sockets.open(host(), port, trusted()).unwrap();
        assert!(matches!(next(&mut sockets).await, types::Event::SocketOpened(number) if number == socket));
        assert_eq!(sockets.send(socket, b"bonjour".to_vec()), Some(true));
        assert!(matches!(next(&mut sockets).await, types::Event::SocketData(heard) if heard.data == b"bonjour"));
        // Deux à la fois, et une connexion fermée se tait.
        let other = sockets.open(host(), port, trusted()).unwrap();
        assert_eq!(sockets.open(host(), port, trusted()), None);
        sockets.close(other);
        assert_eq!(sockets.send(socket, b"fin".to_vec()), Some(true));
        assert!(matches!(next(&mut sockets).await, types::Event::SocketClosed(number) if number == socket));
        assert!(sockets.lines.is_empty());
    }

    #[test]
    fn unreadable_certificates_are_refused() {
        assert!(config(None, vec![vec![1, 2, 3]]).is_none());
        assert!(config(Some(sockets::Identity { certificates: Vec::new(), key: vec![1] }), Vec::new()).is_none());
        assert!(config(None, Vec::new()).is_some());
    }
}
