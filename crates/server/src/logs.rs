//! Les journaux montrés dans l'interface.
//!
//! Genkano retient ses propres messages depuis son démarrage. Avec systemd,
//! l'installateur lui ouvre aussi le journal de ses services, et seulement d'eux :
//! un programme à part les lit, et répond par une prise (voir
//! `write_journal_reader` dans `installer/install.sh`). Le serveur lui envoie un
//! seul mot, le nom d'un service, et ne peut rien lire d'autre de la machine.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing_subscriber::fmt::MakeWriter;

/// Assez pour remonter quelques heures, sans peser sur la mémoire.
const KEPT: usize = 1000;
/// Au-delà, une ligne est coupée.
const LONGEST: usize = 2000;
/// Mille longues lignes, avec ce que le journal écrit autour.
#[cfg(unix)]
const MAX_ANSWER: u64 = 16 * 1024 * 1024;
#[cfg(unix)]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(8);

/// Ce qui écrit un journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Service {
    /// Genkano lui-même, avec ses extensions.
    Home,
    Mqtt,
    Zigbee,
    Matter,
    /// Les mises à jour demandées dans l'interface.
    Update,
}

impl Service {
    #[cfg(unix)]
    const ALL: [Self; 5] = [Self::Home, Self::Mqtt, Self::Zigbee, Self::Matter, Self::Update];

    /// Son nom pour l'installateur.
    #[cfg(unix)]
    fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Mqtt => "mqtt",
            Self::Zigbee => "zigbee",
            Self::Matter => "matter",
            Self::Update => "update",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    /// Le mot de chaque programme.
    fn read(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "trace" | "debug" => Self::Debug,
            "info" | "notice" => Self::Info,
            "warn" | "warning" => Self::Warning,
            "error" | "fatal" => Self::Error,
            _ => return None,
        })
    }

    /// L'importance donnée par systemd, de 0 à 7.
    #[cfg(unix)]
    fn of_priority(priority: &str) -> Self {
        match priority {
            "0" | "1" | "2" | "3" => Self::Error,
            "4" => Self::Warning,
            "7" => Self::Debug,
            _ => Self::Info,
        }
    }
}

/// Un message, sans ce que chaque programme écrit devant.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Line {
    at_ms: u64,
    level: Level,
    /// L'extension qui l'a écrit.
    extension: Option<String>,
    text: String,
}

impl Line {
    fn read(at_ms: u64, usual: Level, raw: &str) -> Self {
        let raw = plain(raw);
        let (level, extension, text) = understand(raw.trim());
        Self { at_ms, level: level.unwrap_or(usual), extension, text }
    }
}

/// Les journaux, comme l'interface les reçoit.
#[derive(Debug, Serialize)]
pub(crate) struct Shown {
    /// Ceux que cette installation peut montrer.
    services: Vec<Service>,
    /// Rien d'avant le démarrage de Genkano n'est gardé.
    since_start: bool,
    lines: Vec<Line>,
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

#[derive(Debug, Error)]
pub(crate) enum LogError {
    #[error("Le journal de la machine ne répond pas.")]
    Silent,
}

/// Retient les derniers messages de Genkano en plus de les écrire.
#[derive(Debug, Clone, Default)]
pub struct Recent(Arc<Mutex<VecDeque<(u64, String)>>>);

impl Recent {
    fn lines(&self) -> Vec<Line> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.iter().map(|(at_ms, raw)| Line::read(*at_ms, Level::Info, raw)).collect()
    }
}

impl Write for Recent {
    /// Un message arrive toujours entier.
    fn write(&mut self, message: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(message);
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() == KEPT {
            kept.pop_front();
        }
        // La coupe finale vient après le retrait des couleurs.
        kept.push_back((now_ms(), text.chars().take(2 * LONGEST).collect()));
        drop(kept);
        io::stderr().write_all(message)?;
        Ok(message.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().flush()
    }
}

impl<'a> MakeWriter<'a> for Recent {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// Les journaux de cette installation.
#[derive(Debug, Default)]
pub struct Logs {
    recent: Recent,
    journal: Option<PathBuf>,
}

impl Logs {
    /// `journal` est la prise préparée par l'installateur. Sans elle, seuls les
    /// messages de Genkano depuis son démarrage se lisent.
    pub fn new(recent: Recent, journal: Option<PathBuf>) -> Self {
        Self { recent, journal }
    }

    /// Le journal d'un service, à partir du premier message écrit à `since` ou après.
    pub(crate) async fn read(&self, service: Service, since: u64) -> Result<Shown, LogError> {
        let mut shown = match self.journal(service).await {
            Some(shown) => shown,
            None if service == Service::Home => {
                Shown { services: vec![Service::Home], since_start: true, lines: self.recent.lines() }
            }
            None => return Err(LogError::Silent),
        };
        // Pas un filtre : l'horloge a pu reculer entre deux messages.
        let start = shown.lines.iter().position(|line| line.at_ms >= since).unwrap_or(shown.lines.len());
        shown.lines.drain(..start);
        Ok(shown)
    }

    #[cfg(unix)]
    async fn journal(&self, service: Service) -> Option<Shown> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let path = self.journal.as_ref()?;
        let exchange = async {
            let mut socket = tokio::net::UnixStream::connect(path).await?;
            socket.write_all(format!("{}\n", service.as_str()).as_bytes()).await?;
            let mut answer = Vec::new();
            socket.take(MAX_ANSWER).read_to_end(&mut answer).await?;
            io::Result::Ok(answer)
        };
        // Sans message dans le journal : l'interface le relit sans cesse.
        let answer = tokio::time::timeout(PATIENCE, exchange).await.ok()?.ok()?;
        answered(&String::from_utf8_lossy(&answer))
    }

    #[cfg(not(unix))]
    async fn journal(&self, _: Service) -> Option<Shown> {
        None
    }
}

/// La réponse du lecteur : la liste des services, puis les messages écrits par
/// `journalctl --output json`.
#[cfg(unix)]
fn answered(text: &str) -> Option<Shown> {
    let mut lines = text.lines();
    let names: Vec<&str> = lines.next()?.strip_prefix("services ")?.split_whitespace().collect();
    let services = Service::ALL.into_iter().filter(|service| names.contains(&service.as_str())).collect();
    Some(Shown { services, since_start: false, lines: lines.filter_map(entry).collect() })
}

#[cfg(unix)]
fn entry(json: &str) -> Option<Line> {
    /// Le journal écrit en nombres un texte qui contient des couleurs.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Message {
        Text(String),
        Bytes(Vec<u8>),
    }
    #[derive(Deserialize)]
    struct Entry {
        #[serde(rename = "__REALTIME_TIMESTAMP")]
        at_us: String,
        #[serde(rename = "PRIORITY", default)]
        priority: String,
        #[serde(rename = "MESSAGE")]
        message: Message,
    }
    let Entry { at_us, priority, message } = serde_json::from_str(json).ok()?;
    let text = match message {
        Message::Text(text) => text,
        Message::Bytes(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
    };
    Some(Line::read(at_us.parse::<u64>().ok()? / 1000, Level::of_priority(&priority), &text))
}

/// Retire les couleurs d'un terminal et tout autre caractère invisible.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(if c.is_control() { ' ' } else { c });
        } else if chars.next() == Some('[') {
            // La suite finit par une lettre.
            let _ = chars.find(|c| ('@'..='~').contains(c));
        }
    }
    match plain.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &plain[..end]),
        None => plain,
    }
}

/// Sépare un message de la date et du niveau écrits devant par chaque programme.
fn understand(text: &str) -> (Option<Level>, Option<String>, String) {
    let known = genkano(text).or_else(|| zigbee2mqtt(text)).or_else(|| matter(text));
    known.unwrap_or_else(|| {
        let (level, text) = marked(text);
        (level, None, text.to_owned())
    })
}

type Understood = (Option<Level>, Option<String>, String);

/// « 2027-01-01T04:13:16.123Z  INFO genkano_server::hub: message extension=hilo ».
fn genkano(text: &str) -> Option<Understood> {
    let (date, rest) = text.split_once(' ')?;
    if !date.ends_with('Z') || !is_date(date) {
        return None;
    }
    let (level, rest) = rest.trim_start().split_once(' ')?;
    let level = Level::read(level)?;
    // L'endroit du programme n'apprend rien à qui lit son journal.
    let (_, message) = rest.split_once(": ").filter(|(place, _)| !place.contains(' '))?;
    let (extension, message) = match author(message) {
        Some((name, message)) => (Some(name), message),
        None => (None, message.to_owned()),
    };
    Some((Some(level), extension, message))
}

/// L'extension qui parle, et le message sans elle. La dernière mention est celle
/// de l'hôte : un message d'extension ne se fait pas passer pour une autre.
fn author(message: &str) -> Option<(String, String)> {
    const FIELD: &str = " extension=";
    let start = message.rfind(FIELD)?;
    let rest = &message[start + FIELD.len()..];
    let (name, after) = rest.split_once(' ').unwrap_or((rest, ""));
    let name = name.trim_matches('"');
    let known = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    known.then(|| (name.to_owned(), format!("{} {after}", &message[..start]).trim_end().to_owned()))
}

/// « [2026-12-31 20:46:17] info:  z2m: message ».
fn zigbee2mqtt(text: &str) -> Option<Understood> {
    let (date, rest) = text.strip_prefix('[')?.split_once("] ")?;
    let (level, message) = rest.split_once(':').filter(|_| is_date(date))?;
    let message = message.trim_start();
    Some((Some(Level::read(level.trim())?), None, message.strip_prefix("z2m: ").unwrap_or(message).to_owned()))
}

/// « 2026-12-31 20:46:17.123 NOTICE Controller  message ».
fn matter(text: &str) -> Option<Understood> {
    let mut words = text.split_whitespace();
    let _ = words.next().filter(|date| is_date(date))?;
    let _ = words.next().filter(|time| time.contains(':'))?;
    let level = Level::read(words.next()?)?;
    Some((Some(level), None, words.collect::<Vec<_>>().join(" ")))
}

fn is_date(text: &str) -> bool {
    let mut parts = text.splitn(3, '-');
    let year = parts.next().is_some_and(|year| year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()));
    year && parts.count() == 2
}

/// Le courtier, qui date en secondes, puis les mots de l'installateur.
fn marked(text: &str) -> (Option<Level>, &str) {
    let seconds = |date: &str| date.len() >= 10 && date.bytes().all(|b| b.is_ascii_digit());
    let text = text.split_once(": ").filter(|(date, _)| seconds(date)).map_or(text, |(_, rest)| rest);
    for (mark, level) in
        [("Erreur : ", Level::Error), ("Error: ", Level::Error), ("Warning: ", Level::Warning), ("! ", Level::Warning)]
    {
        if let Some(rest) = text.strip_prefix(mark) {
            return (Some(level), rest);
        }
    }
    (None, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (Level, Option<String>, String) {
        let Line { level, extension, text, .. } = Line::read(0, Level::Info, raw);
        (level, extension, text)
    }

    #[test]
    fn each_program_is_understood() {
        for (raw, level, text) in [
            (
                "\u{1b}[2m2027-01-01T04:13:16.123456Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m \u{1b}[2mgenkano_extension::mqtt\u{1b}[0m\u{1b}[2m:\u{1b}[0m connecté au courtier MQTT\n",
                Level::Info,
                "connecté au courtier MQTT",
            ),
            (
                "[2026-12-31 20:46:17] \u{1b}[31merror\u{1b}[39m: \tz2m: Failed to start zigbee-herdsman",
                Level::Error,
                "Failed to start zigbee-herdsman",
            ),
            ("[2026-12-31 20:46:17] warning: \tzh:ember: lent", Level::Warning, "zh:ember: lent"),
            ("2026-12-31 20:46:17.123 NOTICE MatterServer   Listening", Level::Info, "MatterServer Listening"),
            ("1735689600: Warning: lent", Level::Warning, "lent"),
            ("1735689600: New connection from 127.0.0.1", Level::Info, "New connection from 127.0.0.1"),
            ("Erreur : l'archive est abîmée", Level::Error, "l'archive est abîmée"),
            ("  ! pas de place", Level::Warning, "pas de place"),
            ("    at Object.<anonymous> (index.js:12)", Level::Info, "at Object.<anonymous> (index.js:12)"),
            ("", Level::Info, ""),
        ] {
            assert_eq!(read(raw), (level, None, text.to_owned()), "{raw}");
        }
    }

    #[test]
    fn an_extension_signs_its_messages() {
        let start = "2027-01-01T04:13:16.123456Z  WARN genkano_extension::runtime: ";
        let hilo = || Some("hilo".to_owned());
        assert_eq!(read(&format!("{start}panne extension=hilo")), (Level::Warning, hilo(), "panne".into()));
        assert_eq!(
            read(&format!("{start}arrêtée extension=\"hilo\" delay=1s")),
            (Level::Warning, hilo(), "arrêtée delay=1s".into())
        );
        // Une extension ne signe pas du nom d'une autre.
        assert_eq!(
            read(&format!("{start}faux extension=zigbee extension=hilo")),
            (Level::Warning, hilo(), "faux extension=zigbee".into())
        );
    }

    #[test]
    fn a_long_line_is_cut() {
        let text = read(&"é".repeat(LONGEST + 1)).2;
        assert_eq!(text.chars().count(), LONGEST + 1);
        assert!(text.ends_with('…'));
    }

    #[tokio::test]
    async fn the_latest_messages_are_kept() {
        let mut recent = Recent::default();
        for number in 0..=KEPT {
            recent.write_all(format!("message {number}\n").as_bytes()).unwrap();
        }
        let logs = Logs::new(recent, None);
        let shown = logs.read(Service::Home, 0).await.unwrap();
        assert!(shown.since_start);
        assert_eq!(shown.services, [Service::Home]);
        assert_eq!((shown.lines.len(), shown.lines[0].text.as_str()), (KEPT, "message 1"));
        assert!(logs.read(Service::Home, u64::MAX).await.unwrap().lines.is_empty());
        assert!(logs.read(Service::Zigbee, 0).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_journal_of_a_service_is_read() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let path = std::env::temp_dir().join(format!("genkano-{}-journal", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let logs = Logs::new(Recent::default(), Some(path.clone()));
        let reader = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut asked = String::new();
            BufReader::new(&mut socket).read_line(&mut asked).await.unwrap();
            assert_eq!(asked, "zigbee\n");
            let answer = concat!(
                "services home zigbee inconnu\n",
                "{\"__REALTIME_TIMESTAMP\":\"1000000\",\"PRIORITY\":\"6\",\"MESSAGE\":\"ancien\"}\n",
                "{\"__REALTIME_TIMESTAMP\":\"3000000\",\"PRIORITY\":\"3\",\"MESSAGE\":\"arrêté\"}\n",
                "{\"__REALTIME_TIMESTAMP\":\"2000000\",\"PRIORITY\":\"6\",\"MESSAGE\":[27,91,51,49,109,79,75]}\n",
                "abîmé\n",
            );
            socket.write_all(answer.as_bytes()).await.unwrap();
        };
        let (shown, ()) = tokio::join!(logs.read(Service::Zigbee, 2500), reader);
        let shown = shown.unwrap();
        assert!(!shown.since_start);
        assert_eq!(shown.services, [Service::Home, Service::Zigbee]);
        let line = |at_ms, level, text: &str| Line { at_ms, level, extension: None, text: text.into() };
        // L'horloge a reculé : le message suivant reste montré.
        assert_eq!(shown.lines, [line(3000, Level::Error, "arrêté"), line(2000, Level::Info, "OK")]);

        // Le lecteur a disparu : Genkano montre au moins ses propres messages.
        drop(listener);
        assert!(logs.read(Service::Home, 0).await.unwrap().since_start);
        std::fs::remove_file(path).unwrap();
    }
}
