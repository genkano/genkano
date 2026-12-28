//! Lance Rusty Home.

use std::error::Error;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use axum::serve::ListenerExt;
use axum_server::accept::NoDelayAcceptor;
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use rusty_home_server::{Accounts, Api, Certificate, Store, own_certificate, private_file, real, router, simulate};
use rusty_home_zigbee::Credentials;
use tokio::net::{TcpListener, TcpStream};

const USAGE: &str = "Usage : rusty-home [options]

  --zigbee2mqtt COURTIER   relie les appareils de ce courtier MQTT, « hôte » ou « hôte:port »
  --matter SERVEUR         relie les appareils de ce serveur Matter, « hôte » ou « hôte:port »
                           (sans ces deux options, la maison est simulée)
  --adresse IP:PORT        adresse d'écoute (127.0.0.1:8420 par défaut)
  --donnees FICHIER        sauvegarde du plan et des comptes (rusty-home.db par défaut, inutilisée si la maison est simulée)
  --certificat FICHIER     certificat PEM pour chiffrer la connexion, avec --cle
  --cle FICHIER            clé PEM de ce certificat
  --sans-chiffrement       n'en crée pas un quand le serveur est ouvert au réseau
  --interface DOSSIER      interface compilée (ui/build par défaut)
  --fichier-code FICHIER   y écrit le code du premier compte au lieu de l'afficher,
                           pour un service dont l'affichage part dans le journal
  --version                affiche la version

Si le courtier demande un compte : variables MQTT_USERNAME et MQTT_PASSWORD.";

#[derive(Debug, PartialEq)]
struct Options {
    broker: Option<(String, u16)>,
    matter: Option<(String, u16)>,
    address: SocketAddr,
    data: PathBuf,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    plain: bool,
    interface: PathBuf,
    code_file: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "--aide") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|arg| arg == "--version") {
        println!("rusty-home {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let options = match parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("Erreur : {error}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Erreur : {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        broker: None,
        matter: None,
        address: SocketAddr::from(([127, 0, 0, 1], 8420)),
        data: "rusty-home.db".into(),
        certificate: None,
        key: None,
        plain: false,
        interface: "ui/build".into(),
        code_file: None,
    };
    let mut args = args.iter();
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("il manque la valeur de {name}"));
        match name.as_str() {
            "--zigbee2mqtt" => options.broker = Some(host(value()?, 1883)?),
            "--matter" => options.matter = Some(host(value()?, 5580)?),
            "--adresse" => {
                let text = value()?;
                options.address = text.parse().map_err(|_| format!("adresse invalide : {text}"))?;
            }
            "--donnees" => options.data = value()?.into(),
            "--certificat" => options.certificate = Some(value()?.into()),
            "--cle" => options.key = Some(value()?.into()),
            "--sans-chiffrement" => options.plain = true,
            "--interface" => options.interface = value()?.into(),
            "--fichier-code" => options.code_file = Some(value()?.into()),
            _ => return Err(format!("option inconnue : {name}")),
        }
    }
    if options.certificate.is_some() != options.key.is_some() {
        return Err("--certificat et --cle vont ensemble".into());
    }
    Ok(options)
}

/// Lit « hôte » ou « hôte:port ».
fn host(text: &str, usual: u16) -> Result<(String, u16), String> {
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| format!("port invalide : {port}"))?),
        None => (text, usual),
    };
    if host.is_empty() { Err("le nom de l'hôte est vide".into()) } else { Ok((host.into(), port)) }
}

async fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let index = options.interface.join("index.html");
    if !index.is_file() {
        tracing::warn!("interface absente de {}, la compiler avec « npm run build »", options.interface.display());
    }
    let listener = TcpListener::bind(options.address)
        .await
        .map_err(|error| format!("impossible d'écouter sur {} : {error}", options.address))?;
    let address = listener.local_addr()?;
    let zigbee = options.broker.clone().map(|(host, port)| {
        let account = std::env::var("MQTT_USERNAME").ok().zip(std::env::var("MQTT_PASSWORD").ok());
        let credentials = account.map(|(username, password)| Credentials { username, password });
        rusty_home_zigbee::Config { port, credentials, ..rusty_home_zigbee::Config::new(host) }
    });
    let matter = options.matter.clone().map(|(host, port)| rusty_home_matter::Config { host, port });
    let (hub, accounts) = if zigbee.is_none() && matter.is_none() {
        (simulate()?, None)
    } else {
        let store = Arc::new(Store::open(&options.data)?);
        (real(zigbee, matter, Arc::clone(&store))?, Some(Arc::new(Accounts::new(store)?)))
    };
    let certificate = certificate(&options, accounts.is_some())?;

    let scheme = if certificate.is_some() { "https" } else { "http" };
    println!("Rusty Home est prêt : {scheme}://{address}");
    if let Some(accounts) = &accounts {
        announce_code(accounts.setup_code().await?, options.code_file.as_deref())?;
    }
    let api = Api { hub, accounts, encrypted: certificate.is_some() };
    let service = router(api, &options.interface).into_make_service_with_connect_info::<SocketAddr>();
    let serve = async {
        match certificate {
            None => axum::serve(listener.tap_io(send_at_once), service).await,
            Some(Certificate { chain, key }) => {
                let tls = RustlsConfig::from_pem(chain, key).await?;
                let acceptor = RustlsAcceptor::new(tls).acceptor(NoDelayAcceptor::new());
                axum_server::from_tcp(listener.into_std()?)?.acceptor(acceptor).serve(service).await
            }
        }
    };
    tokio::select! {
        result = serve => Ok(result?),
        result = stopped() => Ok(result?),
    }
}

/// Donne le code du premier compte. Dans un fichier, seul le compte système du
/// service le lit, et il disparaît au démarrage suivant s'il ne sert plus.
fn announce_code(code: Option<&str>, file: Option<&Path>) -> std::io::Result<()> {
    let Some(path) = file else {
        if let Some(code) = code {
            println!("Pour créer le premier compte, saisir ce code dans l'interface : {code}");
        }
        return Ok(());
    };
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    if let Some(code) = code {
        writeln!(private_file(path)?, "{code}")?;
        println!("Le code du premier compte est dans {}", path.display());
    }
    Ok(())
}

/// Envoie chaque message sans attendre le suivant. Sinon, le système retient un
/// changement d'état jusqu'à 40 ms pour le grouper avec d'autres.
fn send_at_once(connection: &mut TcpStream) {
    if let Err(error) = connection.set_nodelay(true) {
        tracing::debug!(%error, "envoi immédiat impossible");
    }
}

/// Le certificat à utiliser. Hors de cette machine, un mot de passe ne circule
/// jamais en clair sans une demande explicite.
fn certificate(options: &Options, has_accounts: bool) -> Result<Option<Certificate>, Box<dyn Error>> {
    if let (Some(chain), Some(key)) = (&options.certificate, &options.key) {
        let read = |path: &PathBuf| std::fs::read(path).map_err(|error| format!("{} : {error}", path.display()));
        return Ok(Some(Certificate { chain: read(chain)?, key: read(key)? }));
    }
    let address = options.address.ip();
    if address.is_loopback() || !has_accounts {
        return Ok(None);
    }
    if options.plain {
        tracing::warn!("connexion non chiffrée : les mots de passe circulent en clair sur le réseau");
        return Ok(None);
    }
    let (certificate, fingerprint) = own_certificate(&options.data.with_extension("pem"), address)?;
    println!("Le navigateur demandera une confirmation. Empreinte SHA-256 du certificat :\n{fingerprint}");
    Ok(Some(certificate))
}

/// Attend Ctrl+C ou une demande d'arrêt du système.
async fn stopped() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Options, String> {
        parse(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn options_are_checked() {
        assert!(parsed(&[]).unwrap().address.ip().is_loopback());
        assert_eq!(parsed(&["--zigbee2mqtt", "pi"]).unwrap().broker, Some(("pi".into(), 1883)));
        assert_eq!(parsed(&["--zigbee2mqtt", "pi:1884"]).unwrap().broker, Some(("pi".into(), 1884)));
        assert_eq!(parsed(&["--matter", "pi"]).unwrap().matter, Some(("pi".into(), 5580)));
        for wrong in
            [&["--zigbee2mqtt"][..], &["--zigbee2mqtt", "pi:x"], &["--adresse", "ici"], &["--autre"], &["--cle", "x"]]
        {
            assert!(parsed(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_code_file_follows_the_code() {
        let path = std::env::temp_dir().join(format!("rusty-home-{}-code", std::process::id()));
        for code in ["ancien", "nouveau"] {
            announce_code(Some(code), Some(&path)).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{code}\n"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        announce_code(None, Some(&path)).unwrap();
        assert!(!path.exists());
        announce_code(None, Some(&path)).unwrap();
    }
}
