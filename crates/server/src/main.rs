//! Lance Rusty Home.

use std::error::Error;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use rusty_home_server::{Store, router, simulate, zigbee};
use rusty_home_zigbee::{Config, Credentials};
use tokio::net::TcpListener;

const USAGE: &str = "Usage : rusty-home [options]

  --zigbee2mqtt COURTIER   relie les appareils de ce courtier MQTT, « hôte » ou « hôte:port »
                           (sans cette option, la maison est simulée)
  --adresse IP:PORT        adresse d'écoute (127.0.0.1:8420 par défaut)
  --donnees FICHIER        sauvegarde du plan (rusty-home.db par défaut, inutilisée si la maison est simulée)
  --interface DOSSIER      interface compilée (ui/build par défaut)

Si le courtier demande un compte : variables MQTT_USERNAME et MQTT_PASSWORD.";

#[derive(Debug, PartialEq)]
struct Options {
    broker: Option<(String, u16)>,
    address: SocketAddr,
    data: PathBuf,
    interface: PathBuf,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "--aide") {
        println!("{USAGE}");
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
        address: SocketAddr::from(([127, 0, 0, 1], 8420)),
        data: "rusty-home.db".into(),
        interface: "ui/build".into(),
    };
    let mut args = args.iter();
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("il manque la valeur de {name}"));
        match name.as_str() {
            "--zigbee2mqtt" => options.broker = Some(broker(value()?)?),
            "--adresse" => {
                let text = value()?;
                options.address = text.parse().map_err(|_| format!("adresse invalide : {text}"))?;
            }
            "--donnees" => options.data = value()?.into(),
            "--interface" => options.interface = value()?.into(),
            _ => return Err(format!("option inconnue : {name}")),
        }
    }
    Ok(options)
}

fn broker(text: &str) -> Result<(String, u16), String> {
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| format!("port invalide : {port}"))?),
        None => (text, 1883),
    };
    if host.is_empty() { Err("le nom du courtier est vide".into()) } else { Ok((host.into(), port)) }
}

async fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let index = options.interface.join("index.html");
    if !index.is_file() {
        tracing::warn!("interface absente de {}, la compiler avec « npm run build »", options.interface.display());
    }
    let listener = TcpListener::bind(options.address)
        .await
        .map_err(|error| format!("impossible d'écouter sur {} : {error}", options.address))?;
    if !options.address.ip().is_loopback() {
        tracing::warn!("aucun compte n'existe encore : tout le réseau local peut piloter la maison");
    }
    let hub = match options.broker {
        None => simulate()?,
        Some((host, port)) => {
            let account = std::env::var("MQTT_USERNAME").ok().zip(std::env::var("MQTT_PASSWORD").ok());
            let credentials = account.map(|(username, password)| Credentials { username, password });
            zigbee(Config { port, credentials, ..Config::new(host) }, Store::open(&options.data)?)?
        }
    };
    println!("Rusty Home est prêt : http://{}", listener.local_addr()?);
    tokio::select! {
        result = axum::serve(listener, router(hub, &options.interface)) => Ok(result?),
        result = stopped() => Ok(result?),
    }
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
        for wrong in [&["--zigbee2mqtt"][..], &["--zigbee2mqtt", "pi:x"], &["--adresse", "ici"], &["--autre"]] {
            assert!(parsed(wrong).is_err(), "{wrong:?}");
        }
    }
}
