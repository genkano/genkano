//! Le journal montré dans l'interface : les messages de Genkano et de ses
//! extensions depuis son démarrage, gardés en mémoire.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tracing_subscriber::fmt::MakeWriter;

/// Assez pour remonter quelques heures, sans peser sur la mémoire.
const KEPT: usize = 1000;
/// Au-delà, une ligne est coupée.
const LONGEST: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    fn read(word: &str) -> Option<Self> {
        Some(match word {
            "TRACE" | "DEBUG" => Self::Debug,
            "INFO" => Self::Info,
            "WARN" => Self::Warning,
            "ERROR" => Self::Error,
            _ => return None,
        })
    }
}

/// Un message, sans la date ni le niveau écrits devant.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Line {
    at_ms: u64,
    level: Level,
    /// L'extension qui l'a écrit.
    extension: Option<String>,
    text: String,
}

impl Line {
    fn read(at_ms: u64, raw: &str) -> Self {
        let raw = plain(raw);
        let (level, extension, text) =
            understood(raw.trim()).unwrap_or_else(|| (Level::Info, None, raw.trim().to_owned()));
        Self { at_ms, level, extension, text }
    }

    /// Une ligne de l'installateur, avec les marques de ses fonctions `step`,
    /// `note` et `die`. Rien pour une ligne vide.
    pub(crate) fn installer(at_ms: u64, raw: &str) -> Option<Self> {
        let raw = plain(raw);
        let raw = raw.trim();
        let (level, text) = if let Some(text) = raw.strip_prefix("Erreur : ") {
            (Level::Error, text)
        } else if let Some(text) = raw.strip_prefix("! ") {
            (Level::Warning, text)
        } else {
            (Level::Info, raw.strip_prefix("==> ").unwrap_or(raw))
        };
        (!text.is_empty()).then(|| Self { at_ms, level, extension: None, text: text.to_owned() })
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

/// Retient les derniers messages de Genkano en plus de les écrire.
#[derive(Debug, Clone, Default)]
pub struct Logs(Arc<Mutex<VecDeque<(u64, String)>>>);

impl Logs {
    /// À partir du premier message écrit à `since` ou après.
    pub(crate) fn read(&self, since: u64) -> Vec<Line> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Pas un filtre : l'horloge a pu reculer entre deux messages.
        kept.iter().skip_while(|(at_ms, _)| *at_ms < since).map(|(at_ms, raw)| Line::read(*at_ms, raw)).collect()
    }
}

impl Write for Logs {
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

impl<'a> MakeWriter<'a> for Logs {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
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

/// « 2027-01-01T04:13:16.123Z  INFO genkano_server::hub: message extension=hilo ».
fn understood(text: &str) -> Option<(Level, Option<String>, String)> {
    let (_, rest) = text.split_once(' ')?;
    let (level, rest) = rest.trim_start().split_once(' ')?;
    let level = Level::read(level)?;
    // L'endroit du programme n'apprend rien à qui lit son journal.
    let (_, message) = rest.split_once(": ").filter(|(place, _)| !place.contains(' '))?;
    let (extension, message) = match author(message) {
        Some((name, message)) => (Some(name), message),
        None => (None, message.to_owned()),
    };
    Some((level, extension, message))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (Level, Option<String>, String) {
        let Line { level, extension, text, .. } = Line::read(0, raw);
        (level, extension, text)
    }

    #[test]
    fn a_message_loses_its_date_and_colors() {
        let colored = "\u{1b}[2m2027-01-01T04:13:16.123456Z\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m \u{1b}[2mgenkano_extension::mqtt\u{1b}[0m\u{1b}[2m:\u{1b}[0m courtier injoignable\n";
        assert_eq!(read(colored), (Level::Error, None, "courtier injoignable".into()));
        assert_eq!(read("autre chose"), (Level::Info, None, "autre chose".into()));
        assert_eq!(read(""), (Level::Info, None, String::new()));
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

    #[test]
    fn the_latest_messages_are_kept() {
        let mut logs = Logs::default();
        for number in 0..=KEPT {
            logs.write_all(format!("message {number}\n").as_bytes()).unwrap();
        }
        let lines = logs.read(0);
        assert_eq!((lines.len(), lines[0].text.as_str()), (KEPT, "message 1"));
        assert!(logs.read(u64::MAX).is_empty());
    }

    #[test]
    fn a_clock_set_back_hides_nothing() {
        let logs = Logs::default();
        logs.0.lock().unwrap().extend([(1, "a".into()), (3, "b".into()), (2, "c".into())]);
        let texts: Vec<String> = logs.read(3).into_iter().map(|line| line.text).collect();
        assert_eq!(texts, ["b", "c"]);
    }
}
