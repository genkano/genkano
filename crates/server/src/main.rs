//! Lance Genkano.

use std::error::Error;
use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use axum::serve::ListenerExt;
use axum_server::accept::NoDelayAcceptor;
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use genkano_server::{
    Accounts, Address, Api, Backups, Broker, Certificate, Kept, Logs, MatterServer, Recent, Remote, STORE, Site, Store,
    Updates, back_up_nightly, compile, finish_restore, look_daily, look_in_store_daily, outside_router,
    own_certificate, private_file, real, router, simulate,
};
use tokio::net::{TcpListener, TcpStream};

/// Réservé au serveur, qui se lance ainsi pour compiler une extension.
const COMPILE: &str = "--compile-extension";
const USAGE: &str = "Usage : genkano [options]

  --zigbee2mqtt COURTIER   relie les appareils de ce courtier MQTT, « hôte » ou « hôte:port »
  --matter SERVEUR         relie les appareils de ce serveur Matter, « hôte » ou « hôte:port »
  --esphome                relie seulement des appareils ESPHome, ajoutés dans l'interface
                           (toujours possible avec l'une des deux options précédentes ;
                           sans aucune des trois, la maison est simulée)
  --address IP:PORT        adresse d'écoute (127.0.0.1:8420 par défaut)
  --data FICHIER           sauvegarde du plan et des comptes (genkano.db par défaut, inutilisée si la maison est simulée)
  --backups DOSSIER        copies de cette sauvegarde, une par nuit (genkano.backups à côté d'elle par défaut)
  --certificate FICHIER    certificat PEM pour chiffrer la connexion, avec --key
  --key FICHIER            clé PEM de ce certificat
  --no-encryption          n'en crée pas un quand le serveur est ouvert au réseau
  --interface DOSSIER      interface compilée (ui/build par défaut)
  --extensions DOSSIER     extensions livrées, compilées (extensions/target/wasm32-wasip2/release par défaut)
  --code-file FICHIER      y écrit le code du premier compte au lieu de l'afficher,
                           pour un service dont l'affichage part dans le journal
  --updates DOSSIER        où demander une mise à jour à genkanoctl, qui écrit son résultat à côté
  --journal PRISE          où lire le journal des services installés par genkanoctl
  --store ADRESSE          magasin d'extensions, à la place de celui de Genkano
  --cloudflared FICHIER    programme cloudflared à utiliser pour l'accès depuis Internet,
                           au lieu de celui que Genkano télécharge
  --version                affiche la version

Si le courtier demande un compte : variables MQTT_USERNAME et MQTT_PASSWORD.";

#[derive(Debug, PartialEq)]
struct Options {
    broker: Option<(String, u16)>,
    matter: Option<(String, u16)>,
    esphome: bool,
    address: SocketAddr,
    data: PathBuf,
    backups: Option<PathBuf>,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    plain: bool,
    interface: PathBuf,
    extensions: PathBuf,
    code_file: Option<PathBuf>,
    updates: Option<PathBuf>,
    journal: Option<PathBuf>,
    store: String,
    cloudflared: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let recent = Recent::default();
    tracing_subscriber::fmt().with_writer(recent.clone()).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|arg| arg == "--version") {
        println!("genkano {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if let [name, folder] = &args[..]
        && name == COMPILE
    {
        return compile_extension(folder.into());
    }
    let options = match parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("Erreur : {error}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(options, recent).await {
        Ok(End::Stopped) => ExitCode::SUCCESS,
        Ok(End::Restored) => restart(),
        Err(error) => {
            eprintln!("Erreur : {error}");
            ExitCode::FAILURE
        }
    }
}

/// Compile l'extension lue sur l'entrée, pour le serveur qui a lancé ce programme.
fn compile_extension(folder: PathBuf) -> ExitCode {
    let mut program = Vec::new();
    let read = std::io::stdin().lock().read_to_end(&mut program);
    match read.map_err(|error| error.to_string()).and_then(|_| compile(folder, &program).map_err(|e| e.to_string())) {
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
        esphome: false,
        address: SocketAddr::from(([127, 0, 0, 1], 8420)),
        data: "genkano.db".into(),
        backups: None,
        certificate: None,
        key: None,
        plain: false,
        interface: "ui/build".into(),
        extensions: "extensions/target/wasm32-wasip2/release".into(),
        code_file: None,
        updates: None,
        journal: None,
        store: STORE.into(),
        cloudflared: None,
    };
    let mut args = args.iter();
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("il manque la valeur de {name}"));
        match name.as_str() {
            "--zigbee2mqtt" => options.broker = Some(host(value()?, 1883)?),
            "--matter" => options.matter = Some(host(value()?, 5580)?),
            "--esphome" => options.esphome = true,
            "--address" => {
                let text = value()?;
                options.address = text.parse().map_err(|_| format!("adresse invalide : {text}"))?;
            }
            "--data" => options.data = value()?.into(),
            "--backups" => options.backups = Some(value()?.into()),
            "--certificate" => options.certificate = Some(value()?.into()),
            "--key" => options.key = Some(value()?.into()),
            "--no-encryption" => options.plain = true,
            "--interface" => options.interface = value()?.into(),
            "--extensions" => options.extensions = value()?.into(),
            "--code-file" => options.code_file = Some(value()?.into()),
            "--updates" => options.updates = Some(value()?.into()),
            "--journal" => options.journal = Some(value()?.into()),
            "--cloudflared" => options.cloudflared = Some(value()?.into()),
            "--store" => options.store = store(value()?)?,
            _ => return Err(format!("option inconnue : {name}")),
        }
    }
    if options.certificate.is_some() != options.key.is_some() {
        return Err("--certificate et --key vont ensemble".into());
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

/// Lit l'adresse d'un magasin. Seul celui de la maison peut se passer de chiffrement.
fn store(text: &str) -> Result<String, String> {
    let server: Vec<&str> = text.splitn(4, '/').take(3).collect();
    Address::try_from(server.join("/")).map_err(|error| format!("magasin refusé : {error}"))?;
    Ok(text.trim_end_matches('/').into())
}

/// Genkano s'est d'abord appelé Rusty Home. Dans un conteneur et un paquet
/// Debian, le nom des fichiers a changé : ceux de la même maison sont repris.
fn adopt_old_name(data: &Path) -> std::io::Result<bool> {
    let old = data.with_file_name("rusty-home.db");
    if data.file_name() != Some("genkano.db".as_ref()) || data.exists() || !old.exists() {
        return Ok(false);
    }
    let folder = data.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    for entry in std::fs::read_dir(folder)? {
        let name = entry?.file_name();
        // La base en dernier : après une coupure, le lancement suivant reprend ici.
        if let Some(rest) = name.to_str().and_then(|name| name.strip_prefix("rusty-home."))
            && rest != "db"
        {
            std::fs::rename(folder.join(&name), folder.join(format!("genkano.{rest}")))?;
        }
    }
    std::fs::rename(old, data)?;
    Ok(true)
}

/// Crée au besoin un dossier où seul le serveur peut lire et écrire. Rend son
/// chemin absolu.
fn private_folder(path: &Path) -> std::io::Result<PathBuf> {
    let mut folder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    match folder.create(path) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    path.canonicalize()
}

/// Pourquoi le serveur s'arrête.
enum End {
    Stopped,
    /// Une copie de la maison attend d'être mise en place.
    Restored,
}

/// Remplace ce programme par lui-même. Rien de l'ancienne maison ne reste en
/// mémoire, et un service ne voit pas d'arrêt.
fn restart() -> ExitCode {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let error = match std::env::current_exe() {
            Ok(program) => std::process::Command::new(program).args(std::env::args_os().skip(1)).exec(),
            Err(error) => error,
        };
        eprintln!("Erreur : redémarrage impossible ({error})");
    }
    eprintln!("Relancer Genkano pour finir la restauration.");
    ExitCode::FAILURE
}

async fn run(options: Options, recent: Recent) -> Result<End, Box<dyn Error>> {
    let index = options.interface.join("index.html");
    if !index.is_file() {
        tracing::warn!("interface absente de {}, la compiler avec « npm run build »", options.interface.display());
    }
    let listener = TcpListener::bind(options.address)
        .await
        .map_err(|error| format!("impossible d'écouter sur {} : {error}", options.address))?;
    let address = listener.local_addr()?;
    let broker = options.broker.clone().map(|(host, port)| {
        let credentials = std::env::var("MQTT_USERNAME").ok().zip(std::env::var("MQTT_PASSWORD").ok());
        Broker { host, port, credentials }
    });
    let matter = options.matter.clone().map(|(host, port)| MatterServer { host, port });
    let store = Some(options.store.clone());
    let (hub, accounts, backups, remote) = if broker.is_none() && matter.is_none() && !options.esphome {
        (simulate(Site { shipped: options.extensions.clone(), store, ..Site::default() })?, None, None, None)
    } else {
        if adopt_old_name(&options.data)? {
            println!("La maison de Rusty Home est reprise par Genkano.");
        }
        if finish_restore(&options.data)? {
            println!("La copie choisie est en place.");
        }
        let folder = options.backups.clone().unwrap_or_else(|| options.data.with_extension("backups"));
        let backups = Arc::new(Backups::new(options.data.clone(), folder));
        backups
            .keep_before_update()
            .map_err(|error| format!("mise à jour refusée sans copie de la maison : {error}"))?;
        let home = Arc::new(Store::open(&options.data)?);
        tokio::spawn(back_up_nightly(Arc::downgrade(&backups)));
        let folder = private_folder(&options.data.with_extension("cache"))?;
        let compiler = std::env::current_exe().ok().map(|program| (program, COMPILE.to_owned()));
        let kept = Some(Kept { folder, compiler });
        let site = Site { broker, matter, shipped: options.extensions.clone(), kept, store };
        let tunnel = private_folder(&options.data.with_extension("tunnel"))?;
        let remote = Remote::new(Arc::clone(&home), tunnel, options.cloudflared.clone())?;
        let hub = real(Arc::clone(&home), site)?;
        (hub, Some(Arc::new(Accounts::new(home)?)), Some(backups), Some(Arc::new(remote)))
    };
    let certificate = certificate(&options, accounts.is_some())?;

    let scheme = if certificate.is_some() { "https" } else { "http" };
    println!("Genkano est prêt : {scheme}://{address}");
    if let Some(accounts) = &accounts {
        announce_code(accounts.setup_code().await?, options.code_file.as_deref())?;
    }
    let updates = Arc::new(Updates::new(options.updates.clone()));
    if accounts.is_some() {
        tokio::spawn(look_daily(Arc::downgrade(&updates)));
        tokio::spawn(look_in_store_daily(Arc::downgrade(&hub)));
    }
    let encrypted = certificate.is_some();
    let logs = Arc::new(Logs::new(recent, options.journal.clone()));
    let api = Api {
        hub: Arc::clone(&hub),
        accounts,
        backups: backups.clone(),
        updates,
        logs,
        remote: remote.clone(),
        encrypted,
    };
    let outside = outside_router(api.clone(), &options.interface);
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
    let restored = async {
        match &backups {
            Some(backups) => backups.restored().await,
            None => std::future::pending().await,
        }
    };
    // Dans cette tâche, et non à part : le tunnel tombe avec le serveur.
    let exposed = async {
        match &remote {
            Some(remote) => remote.hold(&hub, outside).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        result = serve => Ok(result.map(|()| End::Stopped)?),
        result = stopped() => Ok(result.map(|()| End::Stopped)?),
        () = restored => Ok(End::Restored),
        () = exposed => Ok(End::Stopped),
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

    #[test]
    fn a_home_named_rusty_home_is_adopted_once() {
        let folder = std::env::temp_dir().join(format!("genkano-{}-adopt", std::process::id()));
        std::fs::create_dir_all(folder.join("rusty-home.backups")).unwrap();
        for (name, text) in [("rusty-home.db", "old"), ("rusty-home.db-journal", "journal"), ("rusty-home.pem", "key")]
        {
            std::fs::write(folder.join(name), text).unwrap();
        }
        let data = folder.join("genkano.db");
        assert!(!adopt_old_name(&folder.join("autre.db")).unwrap());
        assert!(adopt_old_name(&data).unwrap());
        for (name, text) in [("genkano.db", "old"), ("genkano.db-journal", "journal"), ("genkano.pem", "key")] {
            assert_eq!(std::fs::read_to_string(folder.join(name)).unwrap(), text);
        }
        assert!(folder.join("genkano.backups").is_dir());
        // Une maison déjà là n'est jamais remplacée.
        std::fs::write(folder.join("rusty-home.db"), "other").unwrap();
        assert!(!adopt_old_name(&data).unwrap());
        assert_eq!(std::fs::read_to_string(&data).unwrap(), "old");
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn parsed(args: &[&str]) -> Result<Options, String> {
        parse(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn options_are_checked() {
        assert!(parsed(&[]).unwrap().address.ip().is_loopback());
        assert_eq!(parsed(&["--zigbee2mqtt", "pi"]).unwrap().broker, Some(("pi".into(), 1883)));
        assert_eq!(parsed(&["--zigbee2mqtt", "pi:1884"]).unwrap().broker, Some(("pi".into(), 1884)));
        assert_eq!(parsed(&["--matter", "pi"]).unwrap().matter, Some(("pi".into(), 5580)));
        assert!(parsed(&["--esphome"]).unwrap().esphome);
        assert_eq!(parsed(&["--store", "http://pi.local:80/a/"]).unwrap().store, "http://pi.local:80/a");
        assert!(parsed(&["--store", "https://a.example/b/c"]).is_ok());
        assert!(parsed(&["--store", "http://a.example/b"]).is_err());
        for wrong in
            [&["--zigbee2mqtt"][..], &["--zigbee2mqtt", "pi:x"], &["--address", "ici"], &["--autre"], &["--key", "x"]]
        {
            assert!(parsed(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_code_file_follows_the_code() {
        let path = std::env::temp_dir().join(format!("genkano-{}-code", std::process::id()));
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
