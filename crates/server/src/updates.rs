//! Les mises à jour de Rusty Home, demandées depuis l'interface.
//!
//! Le serveur n'a pas le droit de se remplacer. Il dépose une demande dans un
//! dossier, et `rusty-homectl`, lancé en root par le système, la traite. Il n'y
//! lit qu'un mot : installer la dernière version publiée, ou revenir à celle
//! d'avant. Une demande ne choisit donc jamais un programme.

use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::time::sleep;

use crate::store::private_file;

const LATEST: &str = "https://api.github.com/repos/vtalbot/rusty-home/releases/latest";
const PAGE: &str = "https://github.com/vtalbot/rusty-home/releases/tag/v";

/// Le serveur finit d'abord de démarrer.
const SETTLE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Au-delà, plus personne ne traite la demande : une coupure l'a arrêtée.
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// Une version publiée : trois nombres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version([u32; 3]);

impl Version {
    /// Lit « 1.2.3 », suivi ou non du commit d'une version de développement.
    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split('+').next()?.split('.').map(|part| part.parse().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

/// Ce qu'une personne peut demander.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Wanted {
    /// Passer à la dernière version publiée.
    Update,
    /// Revenir à la version d'avant.
    Rollback,
}

impl Wanted {
    fn as_str(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Rollback => "rollback",
        }
    }

    fn read(text: &str) -> Option<Self> {
        [Self::Update, Self::Rollback].into_iter().find(|wanted| wanted.as_str() == text)
    }
}

/// Où en est le travail, dans l'ordre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Download,
    Prepare,
    Backup,
    Restart,
}

impl Step {
    fn read(text: &str) -> Option<Self> {
        Some(match text {
            "download" => Self::Download,
            "prepare" => Self::Prepare,
            "backup" => Self::Backup,
            "restart" => Self::Restart,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Running,
    Done,
    /// La version en marche est restée, ou elle est revenue.
    Failed,
}

/// La dernière demande.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Last {
    wanted: Wanted,
    state: State,
    step: Option<Step>,
}

/// La version gardée, pour y revenir.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Previous {
    version: String,
    /// Elle ne sait pas lire les données actuelles : la maison redeviendrait
    /// celle d'avant la mise à jour.
    restores: bool,
}

/// Ce que l'interface montre en s'ouvrant.
#[derive(Debug, Serialize)]
pub(crate) struct Installed {
    version: &'static str,
    /// L'interface peut demander elle-même une mise à jour.
    automatic: bool,
    previous: Option<Previous>,
    last: Option<Last>,
    published: Option<Published>,
}

/// La dernière version publiée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Published {
    version: String,
    newer: bool,
    /// Ce qui a changé.
    page: String,
}

/// Une mise à jour ne peut pas être cherchée ou demandée.
#[derive(Debug, Error)]
pub(crate) enum UpdateError {
    #[error("Rusty Home n'a pas pu joindre GitHub. Vérifie sa connexion à Internet.")]
    Unreachable,
    #[error("Aucune version publiée n'a été trouvée.")]
    Unreadable,
    #[error("Cette installation se met à jour depuis sa machine.")]
    Manual,
    #[error("Une mise à jour est déjà en cours.")]
    Running,
    #[error("Aucune version précédente n'est gardée.")]
    NoPrevious,
    #[error("La demande n'a pas pu être écrite : {0}.")]
    File(#[from] std::io::Error),
}

/// Les mises à jour de cette installation.
#[derive(Debug, Default)]
pub struct Updates {
    folder: Option<PathBuf>,
    /// La dernière réponse de GitHub.
    published: Mutex<Option<Published>>,
}

/// Les lignes « nom=valeur » écrites par `rusty-homectl`.
fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

/// Une demande en cours, ou abandonnée depuis longtemps.
fn running(path: &Path) -> State {
    let age = std::fs::metadata(path).and_then(|file| file.modified()).ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age > LONGEST) { State::Failed } else { State::Running }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

impl Updates {
    /// `folder` est préparé par l'installateur. Sans lui, l'interface dit
    /// seulement si une version plus récente existe.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder, published: Mutex::default() }
    }

    fn request(folder: &Path) -> PathBuf {
        folder.join("request/wanted")
    }

    pub(crate) fn installed(&self) -> Installed {
        let folder = self.folder.as_deref();
        let previous = folder.and_then(|folder| read(&folder.join("previous"))).and_then(|text| {
            let version = field(&text, "version")?.to_owned();
            Some(Previous { version, restores: field(&text, "restores") == Some("1") })
        });
        Installed {
            version: env!("CARGO_PKG_VERSION"),
            automatic: folder.is_some(),
            previous,
            last: folder.and_then(Self::last),
            published: self.published.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        }
    }

    fn last(folder: &Path) -> Option<Last> {
        // Une demande que personne n'a encore prise.
        if let Some(wanted) = read(&Self::request(folder)).and_then(|text| Wanted::read(text.trim())) {
            return Some(Last { wanted, state: running(&Self::request(folder)), step: None });
        }
        let status = folder.join("status");
        let text = read(&status)?;
        let state = match field(&text, "state")? {
            "running" => running(&status),
            "done" => State::Done,
            _ => State::Failed,
        };
        let step = field(&text, "step").and_then(Step::read);
        Some(Last { wanted: Wanted::read(field(&text, "wanted")?)?, state, step })
    }

    /// Demande à GitHub la dernière version publiée, et la retient.
    pub(crate) async fn published(&self) -> Result<Published, UpdateError> {
        let answer = rusty_home_extension::fetch(LATEST).await.map_err(|reason| {
            tracing::warn!(reason, "recherche d'une nouvelle version impossible");
            UpdateError::Unreachable
        })?;
        let published = newest(&answer, env!("CARGO_PKG_VERSION")).ok_or(UpdateError::Unreadable)?;
        *self.published.lock().unwrap_or_else(PoisonError::into_inner) = Some(published.clone());
        Ok(published)
    }

    /// Dépose une demande pour `rusty-homectl`.
    pub(crate) fn ask(&self, wanted: Wanted) -> Result<(), UpdateError> {
        let folder = self.folder.as_deref().ok_or(UpdateError::Manual)?;
        let Installed { previous, last, .. } = self.installed();
        if matches!(last, Some(Last { state: State::Running, .. })) {
            return Err(UpdateError::Running);
        }
        if wanted == Wanted::Rollback && previous.is_none() {
            return Err(UpdateError::NoPrevious);
        }
        // Renommé à la fin : le système réagit dès que la demande existe.
        let part = folder.join("request/part");
        match std::fs::remove_file(&part) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        writeln!(private_file(&part)?, "{}", wanted.as_str())?;
        std::fs::rename(part, Self::request(folder))?;
        tracing::info!(wanted = wanted.as_str(), "changement de version demandé");
        Ok(())
    }
}

/// Cherche une nouvelle version chaque jour, tant que la maison existe. GitHub
/// ne reçoit que l'adresse de la connexion, rien sur la maison.
pub async fn look_daily(updates: Weak<Updates>) {
    sleep(SETTLE).await;
    loop {
        let Some(updates) = updates.upgrade() else { return };
        let _ = updates.published().await;
        drop(updates);
        sleep(DAY).await;
    }
}

/// La version annoncée par GitHub, comparée à celle-ci.
fn newest(answer: &[u8], installed: &str) -> Option<Published> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }
    let Release { tag_name } = serde_json::from_slice(answer).ok()?;
    let version = tag_name.strip_prefix('v')?;
    let newer = Version::read(version)? > Version::read(installed)?;
    // Relu comme trois nombres, ce texte est sans danger dans une adresse.
    let version = Version::read(version)?.0.map(|part| part.to_string()).join(".");
    Some(Published { page: format!("{PAGE}{version}"), version, newer })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_published_version_is_compared() {
        let answer = |tag: &str| newest(format!(r#"{{"tag_name": "{tag}", "id": 1}}"#).as_bytes(), "0.9.0");
        for (tag, newer) in [("v0.10.0", true), ("v1.0.0", true), ("v0.9.0", false), ("v0.8.12", false)] {
            assert_eq!(answer(tag).unwrap().newer, newer, "{tag}");
        }
        assert_eq!(answer("v1.2.3").unwrap().page, "https://github.com/vtalbot/rusty-home/releases/tag/v1.2.3");
        for tag in ["1.0.0", "v1.0", "v1.0.0.0", "v1.0.0-beta", "v../../x", ""] {
            assert!(answer(tag).is_none(), "{tag}");
        }
        assert!(newest(b"{}", "0.9.0").is_none());
        assert_eq!(Version::read("0.1.0+abcdef.modifie"), Version::read("0.1.0"));
    }

    #[test]
    fn a_request_waits_for_the_system() {
        let folder = std::env::temp_dir().join(format!("rusty-home-{}-updates", std::process::id()));
        std::fs::create_dir_all(folder.join("request")).unwrap();
        assert!(matches!(Updates::default().ask(Wanted::Update), Err(UpdateError::Manual)));
        let updates = Updates::new(Some(folder.clone()));
        assert!(matches!(updates.ask(Wanted::Rollback), Err(UpdateError::NoPrevious)));
        assert!(updates.installed().last.is_none());

        updates.ask(Wanted::Update).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("request/wanted")).unwrap(), "update\n");
        assert!(matches!(updates.ask(Wanted::Update), Err(UpdateError::Running)));

        // Le système prend la demande, puis donne son résultat.
        std::fs::remove_file(folder.join("request/wanted")).unwrap();
        std::fs::write(folder.join("status"), "wanted=update\nstate=done\nstep=\n").unwrap();
        std::fs::write(folder.join("previous"), "version=0.1.0\nrestores=1\n").unwrap();
        let Installed { previous, last, automatic, .. } = updates.installed();
        assert!(automatic);
        assert_eq!(previous, Some(Previous { version: "0.1.0".into(), restores: true }));
        assert_eq!(last, Some(Last { wanted: Wanted::Update, state: State::Done, step: None }));
        updates.ask(Wanted::Rollback).unwrap();
        assert_eq!(
            updates.installed().last,
            Some(Last { wanted: Wanted::Rollback, state: State::Running, step: None })
        );
        std::fs::remove_file(folder.join("request/wanted")).unwrap();
        std::fs::write(folder.join("status"), "wanted=update\nstate=running\nstep=backup\n").unwrap();
        assert_eq!(updates.installed().last.unwrap().step, Some(Step::Backup));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
