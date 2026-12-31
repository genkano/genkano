//! L'accès à la maison depuis Internet, par un tunnel Cloudflare.
//!
//! L'extension prépare le tunnel chez Cloudflare. Ce module garde le nom choisi,
//! lance `cloudflared` et lui ouvre une porte à part : tout ce qui y entre vient
//! d'Internet, et ne passe qu'avec un second facteur.

use std::fs::Permissions;
use std::io::{ErrorKind, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use genkano_extension::{Exposure, ExposureError, Hostname, Route, TunnelSecret, download_within};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixListener};
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

use crate::Hub;
use crate::extensions::ExtensionRefused;
use crate::store::{Store, StoreError, private_file};

const VERSION: &str = "2026.12.2";
const RELEASES: &str = "https://github.com/cloudflare/cloudflared/releases/download";
/// Le programme pèse 40 Mo.
const MAX_PROGRAM: usize = 64 * 1024 * 1024;
const DOWNLOAD: Duration = Duration::from_secs(15 * 60);
/// Les programmes publiés pour Linux, et leur empreinte SHA-256. Changer la
/// version change les deux empreintes.
const X64: (&str, &str) =
    ("cloudflared-linux-amd64", "758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2");
const ARM64: (&str, &str) =
    ("cloudflared-linux-arm64", "4dcab96c353485a9b7f3919c2762f2875560553469460c821a696b6f16e2d947");
/// Celui de cette machine.
const PUBLISHED: Option<(&str, &str)> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(X64)
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some(ARM64)
} else {
    None
};
/// Où Homebrew range le sien.
const HOMEBREW: [&str; 2] = ["/opt/homebrew/bin/cloudflared", "/usr/local/bin/cloudflared"];

const LOOK: Duration = Duration::from_secs(2);
const LOOK_ONLINE: Duration = Duration::from_secs(15);
const ANSWER: Duration = Duration::from_secs(5);
/// Au-delà, il y a de quoi prévenir la personne.
const PATIENCE: Duration = Duration::from_secs(45);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LONGEST_RETRY: Duration = Duration::from_secs(2 * 60);

const NO_PROGRAM: &str =
    "Genkano ne sait pas installer cloudflared sur ce système. Installe-le avec Homebrew : brew install cloudflared.";
const NO_DOWNLOAD: &str = "Le programme de Cloudflare n'a pas pu être téléchargé. Genkano réessaie.";
const NO_START: &str = "Le programme de Cloudflare ne démarre pas. Le journal de Genkano dit pourquoi.";
const NO_LINK: &str = "Cloudflare ne prend pas le tunnel. Vérifie que la box laisse sortir le port 7844. Si le tunnel a été effacé chez Cloudflare, enregistre de nouveau ton domaine avec un jeton.";

/// Un tunnel prêt chez Cloudflare.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tunnel {
    hostname: Hostname,
    route: Route,
    secret: TunnelSecret,
}

/// Où en est le tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Status {
    /// Aucun domaine, ou l'extension est arrêtée.
    Stopped,
    /// Le programme de Cloudflare se télécharge.
    Preparing,
    Connecting,
    Online,
    /// Genkano continue d'essayer.
    Failing {
        problem: &'static str,
    },
}

/// Ce que l'interface montre.
#[derive(Debug, Serialize)]
pub(crate) struct Shown {
    hostname: Option<Hostname>,
    #[serde(flatten)]
    status: Status,
}

/// Le domaine choisi, avec de quoi le préparer.
#[derive(Deserialize)]
pub(crate) struct Wanted {
    hostname: String,
    /// Il ne sert que pour cette demande.
    token: String,
}

/// Le domaine n'est pas en place.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RemoteRefused {
    #[error(transparent)]
    Hostname(#[from] genkano_extension::InvalidHostname),
    #[error(transparent)]
    Exposure(#[from] ExposureError),
    #[error(transparent)]
    Extension(#[from] ExtensionRefused),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

/// L'accès depuis Internet.
pub struct Remote {
    store: Arc<Store>,
    /// Le programme, sa configuration et sa porte. Seul le serveur y entre.
    folder: PathBuf,
    /// Un programme choisi par la personne qui a installé Genkano.
    program: Option<PathBuf>,
    tunnel: watch::Sender<Option<Tunnel>>,
    status: watch::Sender<Status>,
    /// Un seul changement à la fois.
    changing: tokio::sync::Mutex<()>,
}

impl Remote {
    /// Reprend le domaine enregistré. `folder` est un dossier privé.
    pub fn new(store: Arc<Store>, folder: PathBuf, program: Option<PathBuf>) -> Result<Self, StoreError> {
        let tunnel = watch::Sender::new(store.tunnel()?);
        let status = watch::Sender::new(Status::Stopped);
        Ok(Self { store, folder, program, tunnel, status, changing: Default::default() })
    }

    pub(crate) fn shown(&self) -> Shown {
        let hostname = self.tunnel.borrow().as_ref().map(|tunnel| tunnel.hostname.clone());
        Shown { hostname, status: self.status.borrow().clone() }
    }

    /// Prépare un tunnel pour ce nom, et l'ouvre à la place de l'ancien.
    pub(crate) async fn open(&self, hub: &Arc<Hub>, Wanted { hostname, token }: Wanted) -> Result<(), RemoteRefused> {
        let hostname = Hostname::try_from(hostname)?;
        let _changing = self.changing.lock().await;
        let exposer = hub.exposer().await?.ok_or(ExposureError::Stopped)?;
        let secret = TunnelSecret::random().ok_or(ExposureError::Refused)?;
        let token = token.trim().to_owned();
        let exposure = Exposure { hostname: hostname.clone(), token, secret: secret.clone() };
        let route = exposer.expose(exposure).await?;
        let tunnel = Tunnel { hostname, route, secret };
        self.store.save_tunnel(Some(tunnel.clone())).await?;
        self.tunnel.send_replace(Some(tunnel));
        Ok(())
    }

    /// Ferme l'accès et oublie le domaine.
    pub(crate) async fn close(&self) -> Result<(), RemoteRefused> {
        let _changing = self.changing.lock().await;
        self.store.save_tunnel(None).await?;
        self.tunnel.send_replace(None);
        Ok(())
    }

    /// Tient le tunnel tant qu'un domaine est choisi et que l'extension marche.
    /// `outside` sert les visiteurs venus d'Internet. Ne finit jamais.
    pub async fn hold(&self, hub: &Hub, outside: Router) {
        let mut tunnel = self.tunnel.subscribe();
        let mut extensions = hub.extensions.changes();
        loop {
            let wanted = tunnel.borrow_and_update().clone().filter(|_| hub.extensions.exposes());
            let holding = async {
                match &wanted {
                    Some(tunnel) => self.keep(tunnel, &outside).await,
                    None => {
                        self.status.send_replace(Status::Stopped);
                        std::future::pending().await
                    }
                }
            };
            tokio::pin!(holding);
            // Un changement ailleurs, comme une carte, ne coupe pas le tunnel.
            loop {
                tokio::select! {
                    () = &mut holding => {}
                    _ = tunnel.changed() => break,
                    _ = extensions.changed() => {
                        if hub.extensions.exposes() != wanted.is_some() {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Lance le programme, et le relance quand il tombe.
    async fn keep(&self, tunnel: &Tunnel, outside: &Router) {
        let mut retry = FIRST_RETRY;
        loop {
            let since = Instant::now();
            let problem = self.run(tunnel, outside).await;
            // Ce tunnel a tenu longtemps : sa chute n'est pas la suite des précédentes.
            if since.elapsed() > LONGEST_RETRY {
                retry = FIRST_RETRY;
            }
            self.status.send_replace(Status::Failing { problem });
            sleep(retry).await;
            retry = (retry * 2).min(LONGEST_RETRY);
        }
    }

    /// Tient le tunnel jusqu'à sa chute, et rend ce qu'il faut en dire.
    async fn run(&self, tunnel: &Tunnel, outside: &Router) -> &'static str {
        let program = match self.program().await {
            Ok(program) => program,
            Err(problem) => return problem,
        };
        self.status.send_replace(Status::Connecting);
        let (door, port, settings) = match self.settle(tunnel).await {
            Ok(settled) => settled,
            Err(error) => {
                tracing::error!(%error, "tunnel impossible à préparer");
                return NO_START;
            }
        };
        let mut command = Command::new(program);
        command.args(["tunnel", "--config"]).arg(settings).args(["--loglevel", "warn", "run"]);
        // Les variables du serveur contiennent le mot de passe du courtier.
        command.env_clear().env("HOME", &self.folder).current_dir(&self.folder);
        command.stdin(Stdio::null()).stdout(Stdio::null()).kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                tracing::error!(%error, "cloudflared ne démarre pas");
                return NO_START;
            }
        };
        tokio::select! {
            result = axum::serve(door, outside.clone()).into_future() => {
                tracing::error!(?result, "la porte du tunnel s'est fermée");
                NO_START
            }
            result = child.wait() => {
                tracing::warn!(?result, "cloudflared s'est arrêté");
                NO_LINK
            }
            () = self.watch(port) => NO_LINK,
        }
    }

    /// Suit la liaison avec Cloudflare. Ne finit jamais.
    async fn watch(&self, port: u16) {
        let mut lost = Instant::now();
        loop {
            let online = ready(port).await;
            if online {
                lost = Instant::now();
            }
            let status = match online {
                true => Status::Online,
                false if lost.elapsed() > PATIENCE => Status::Failing { problem: NO_LINK },
                false => Status::Connecting,
            };
            self.status.send_if_modified(|known| {
                let changed = *known != status;
                *known = status;
                changed
            });
            sleep(if online { LOOK_ONLINE } else { LOOK }).await;
        }
    }

    /// Ouvre la porte du tunnel et écrit ses réglages.
    async fn settle(
        &self,
        Tunnel { hostname, route, secret }: &Tunnel,
    ) -> std::io::Result<(UnixListener, u16, PathBuf)> {
        let [door, credentials, settings] =
            ["door.sock", "credentials.json", "settings.json"].map(|name| self.folder.join(name));
        forget(&door)?;
        let listener = UnixListener::bind(&door)?;
        write_private(
            &credentials,
            &json!({"AccountTag": route.account, "TunnelSecret": secret.as_str(), "TunnelID": route.tunnel}),
        )?;
        // Le système choisit un port libre, rendu aussitôt au programme.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?.local_addr()?.port();
        // YAML comprend tout JSON.
        write_private(
            &settings,
            &json!({
                "tunnel": route.tunnel,
                "credentials-file": credentials,
                "no-autoupdate": true,
                "metrics": SocketAddr::from((Ipv4Addr::LOCALHOST, port)).to_string(),
                "ingress": [
                    {"hostname": hostname, "service": format!("unix:{}", door.display())},
                    {"service": "http_status:404"},
                ],
            }),
        )?;
        Ok((listener, port, settings))
    }

    /// Le programme à lancer, téléchargé au besoin.
    async fn program(&self) -> Result<PathBuf, &'static str> {
        if let Some(program) = &self.program {
            return Ok(program.clone());
        }
        let Some((name, fingerprint)) = PUBLISHED else {
            return HOMEBREW.into_iter().map(PathBuf::from).find(|path| path.is_file()).ok_or(NO_PROGRAM);
        };
        let path = self.folder.join("cloudflared");
        // Une coupure de courant a pu l'abîmer, une mise à jour en demande un autre.
        if tokio::fs::read(&path).await.is_ok_and(|program| matches_fingerprint(&program, fingerprint)) {
            return Ok(path);
        }
        self.status.send_replace(Status::Preparing);
        let program = fetch(name, fingerprint).await.map_err(|error| {
            tracing::warn!(error, "cloudflared n'a pas pu être téléchargé");
            NO_DOWNLOAD
        })?;
        install(&path, &program).map_err(|error| {
            tracing::error!(%error, "cloudflared n'a pas pu être écrit");
            NO_START
        })?;
        Ok(path)
    }
}

/// Télécharge un programme, et n'accepte que celui attendu.
async fn fetch(name: &str, fingerprint: &str) -> Result<Vec<u8>, String> {
    let program = download_within(&format!("{RELEASES}/{VERSION}/{name}"), MAX_PROGRAM, DOWNLOAD).await?;
    if matches_fingerprint(&program, fingerprint) { Ok(program) } else { Err("empreinte inattendue".into()) }
}

fn matches_fingerprint(program: &[u8], fingerprint: &str) -> bool {
    let digest: String = Sha256::digest(program).iter().map(|byte| format!("{byte:02x}")).collect();
    digest == fingerprint
}

fn forget(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn write_private(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    forget(path)?;
    private_file(path)?.write_all(value.to_string().as_bytes())
}

/// Le programme n'apparaît sous son nom qu'une fois entier.
fn install(path: &Path, program: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let partial = path.with_extension("part");
    forget(&partial)?;
    let mut file = private_file(&partial)?;
    file.write_all(program)?;
    file.set_permissions(Permissions::from_mode(0o700))?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(partial, path)
}

/// Le programme dit qu'au moins une de ses connexions à Cloudflare tient.
async fn ready(port: u16) -> bool {
    let ask = async {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        stream.write_all(b"GET /ready HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n").await?;
        let mut start = [0; 12];
        stream.read_exact(&mut start).await?;
        Ok::<_, std::io::Error>(start)
    };
    matches!(timeout(ANSWER, ask).await, Ok(Ok(start)) if start.ends_with(b" 200"))
}

impl Store {
    fn tunnel(&self) -> Result<Option<Tunnel>, StoreError> {
        let connection = self.connection();
        let query = "SELECT hostname, account, tunnel, secret FROM tunnel";
        let row: Option<(String, String, String, String)> = connection
            .query_row(query, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .optional()?;
        let Some((hostname, account, tunnel, secret)) = row else { return Ok(None) };
        let Ok(hostname) = Hostname::try_from(hostname) else {
            tracing::error!("domaine illisible, accès depuis Internet fermé");
            return Ok(None);
        };
        Ok(Some(Tunnel { hostname, route: Route { account, tunnel }, secret: TunnelSecret::known(secret) }))
    }

    async fn save_tunnel(self: &Arc<Self>, tunnel: Option<Tunnel>) -> Result<(), StoreError> {
        self.run(move |connection| {
            let Some(Tunnel { hostname, route: Route { account, tunnel }, secret }) = tunnel else {
                connection.execute("DELETE FROM tunnel", [])?;
                return Ok(());
            };
            connection.execute(
                "INSERT OR REPLACE INTO tunnel (id, hostname, account, tunnel, secret) VALUES (1, ?1, ?2, ?3, ?4)",
                (hostname.as_str(), account, tunnel, secret.as_str()),
            )?;
            Ok(())
        })
        .await
    }

    /// Un domaine a été choisi.
    pub(crate) fn exposed(&self) -> Result<bool, StoreError> {
        Ok(self.tunnel()?.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_domain_survives_a_restart() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        assert!(!store.exposed().unwrap());
        let tunnel = Tunnel {
            hostname: Hostname::try_from("maison.example.com".to_owned()).unwrap(),
            route: Route { account: "a".into(), tunnel: "b".into() },
            secret: TunnelSecret::known("c".into()),
        };
        store.save_tunnel(Some(tunnel.clone())).await.unwrap();
        assert_eq!(store.tunnel().unwrap(), Some(tunnel));
        store.save_tunnel(None).await.unwrap();
        assert!(!store.exposed().unwrap());
    }

    /// Les deux programmes publiés sont ceux dont l'empreinte est écrite ici.
    #[tokio::test]
    #[ignore = "télécharge 80 Mo depuis GitHub"]
    async fn the_published_program_is_the_expected_one() {
        for (name, fingerprint) in [X64, ARM64] {
            fetch(name, fingerprint).await.unwrap();
        }
    }
}
