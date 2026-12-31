//! Les copies de la maison : une chaque nuit, d'autres à la demande.
//!
//! Une copie contient tout ce que garde Rusty Home, sauf les sessions ouvertes.
//! Elle n'est gardée qu'après une relecture complète. La restaurer prépare un
//! fichier à côté des données, mis en place au démarrage suivant : une coupure
//! de courant laisse ainsi soit l'ancienne maison, soit la nouvelle.

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::body::Body;
use futures_util::StreamExt as _;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, Unit, ZonedDateTime};
use rusqlite::backup::Backup;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::Serialize;
use thiserror::Error as Failure;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Notify;
use tokio::time::sleep;

use crate::store::{Store, StoreError, VERSION, private_file};

/// Une copie de la nuit, à partir de cette heure.
const HOUR: i8 = 3;
/// Temps entre deux vérifications.
const CHECK: Duration = Duration::from_secs(10 * 60);
/// Le serveur finit d'abord de démarrer.
const SETTLE: Duration = Duration::from_secs(60);
/// Les dernières nuits gardées.
const NIGHTS: usize = 7;
/// Les semaines dont la première copie est gardée.
const WEEKS: usize = 5;
/// Les copies faites avant une restauration, et celles faites avant une mise à jour.
const BEFORE: usize = 3;
/// Une maison de 500 entités tient en 100 Mo après deux ans.
const MAX_IMPORT: u64 = 1024 * 1024 * 1024;
/// Un mégaoctet à la fois, pour laisser passer les autres écritures.
const PAGES: i32 = 256;
const PAUSE: Duration = Duration::from_millis(5);
/// La réponse part avant le redémarrage.
const FAREWELL: Duration = Duration::from_millis(500);
const TIME: &str = "%Y%m%d-%H%M%S";

/// Pourquoi une copie existe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Nightly,
    Manual,
    /// Faite juste avant d'en restaurer une autre.
    Before,
    /// Un fichier donné par une personne.
    Imported,
    /// Faite avant qu'une nouvelle version change le format des données. Elle
    /// garde l'ancien format, que la version d'avant sait lire.
    Update,
}

impl Kind {
    const ALL: [(Self, &str); 5] = [
        (Self::Nightly, "nightly"),
        (Self::Manual, "manual"),
        (Self::Before, "before"),
        (Self::Imported, "imported"),
        (Self::Update, "update"),
    ];
}

/// Le nom d'une copie : sa date, puis sa raison. Lire ce nom suffit à refuser
/// tout autre chemin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BackupId {
    /// En temps universel, à la seconde.
    at: DateTime,
    kind: Kind,
}

impl fmt::Display for BackupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = Kind::ALL.iter().find(|(kind, _)| *kind == self.kind).map_or("", |(_, name)| name);
        write!(f, "{}-{name}", self.at.strftime(TIME))
    }
}

impl BackupId {
    pub(crate) fn read(text: &str) -> Option<Self> {
        let (at, name) = text.rsplit_once('-')?;
        let at = DateTime::strptime(TIME, at).ok()?;
        let kind = Kind::ALL.iter().find(|(_, known)| *known == name)?.0;
        let id = Self { at, kind };
        // Une seule écriture par copie.
        (id.to_string() == text).then_some(id)
    }

    fn time(self) -> Timestamp {
        TimeZone::UTC.to_timestamp(self.at).unwrap_or_default()
    }

    fn day(self, zone: &TimeZone) -> Date {
        zone.to_datetime(self.time()).date()
    }
}

/// Une copie, telle que l'interface la montre.
#[derive(Debug, Serialize)]
pub(crate) struct Known {
    id: String,
    kind: Kind,
    at_ms: i64,
    size: u64,
}

/// Les copies, et le problème de la dernière nuit s'il y en a un.
#[derive(Debug, Serialize)]
pub(crate) struct Listed {
    backups: Vec<Known>,
    problem: Option<String>,
}

/// Une copie ne peut pas être faite, lue ou restaurée.
#[derive(Debug, Failure)]
pub(crate) enum BackupError {
    #[error("Cette copie n'existe plus.")]
    Unknown,
    #[error("Ce fichier n'est pas une copie de Rusty Home, ou il est abîmé.")]
    Invalid,
    #[error("Cette copie vient d'une version plus récente de Rusty Home. Mets d'abord Rusty Home à jour.")]
    Newer,
    #[error("Ce fichier est trop gros pour une copie de Rusty Home.")]
    TooBig,
    #[error("Le fichier n'est pas arrivé en entier.")]
    Incomplete,
    #[error("La copie n'a pas pu être écrite : {0}.")]
    File(#[from] std::io::Error),
    #[error("La copie n'a pas pu être écrite : {0}.")]
    Store(#[from] StoreError),
    #[error("La copie a été interrompue.")]
    Interrupted,
}

impl From<rusqlite::Error> for BackupError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Store(error.into())
    }
}

/// Les copies d'une maison.
pub struct Backups {
    data: PathBuf,
    folder: PathBuf,
    /// Une seule opération à la fois.
    working: Arc<tokio::sync::Mutex<()>>,
    problem: Mutex<Option<String>>,
    restored: Notify,
}

/// Le fichier préparé, mis en place au démarrage suivant.
fn waiting(data: &Path) -> PathBuf {
    data.with_extension("restore")
}

/// Met en place la copie choisie avant l'arrêt, s'il y en a une.
///
/// À appeler avant d'ouvrir les données. Rend vrai si la maison a changé.
pub fn finish_restore(data: &Path) -> std::io::Result<bool> {
    let chosen = waiting(data);
    if !chosen.is_file() {
        return Ok(false);
    }
    // Le journal d'une écriture coupée ne doit pas s'appliquer à la nouvelle
    // maison. Une coupure ici ne perd rien : la copie attend encore.
    match std::fs::remove_file(journal(data)) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => sync_folder(data)?,
    }
    std::fs::rename(chosen, data)?;
    sync_folder(data)?;
    Ok(true)
}

fn journal(data: &Path) -> PathBuf {
    let mut name = data.as_os_str().to_owned();
    name.push("-journal");
    name.into()
}

/// Écrit sur le disque un changement de nom.
fn sync_folder(file: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        let folder = file.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// Relit une copie en entier. Une copie plus ancienne passe au format actuel.
fn verify(path: &Path) -> Result<(), BackupError> {
    // Tout refus de SQLite vient ici du contenu du fichier.
    let version: i64 = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|connection| connection.query_row("PRAGMA user_version", [], |row| row.get(0)))
        .map_err(|_| BackupError::Invalid)?;
    match version {
        1..=VERSION => {}
        ..1 => return Err(BackupError::Invalid),
        _ => return Err(BackupError::Newer),
    }
    let store = Store::open(path).map_err(|error| match error {
        StoreError::File(error) => BackupError::File(error),
        _ => BackupError::Invalid,
    })?;
    store.check().map_err(|error| {
        tracing::warn!(%error, "copie refusée");
        BackupError::Invalid
    })
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Un fichier incomplet, effacé s'il ne devient pas une copie.
struct Part(PathBuf);

impl Part {
    fn new(path: PathBuf) -> std::io::Result<Self> {
        remove(&path)?;
        remove(&journal(&path))?;
        private_file(&path)?;
        Ok(Self(path))
    }

    fn keep(self, name: &Path) -> std::io::Result<()> {
        File::open(&self.0)?.sync_all()?;
        std::fs::rename(&self.0, name)?;
        sync_folder(name)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // Renommé, il n'existe plus sous ce nom.
        let _ = remove(&self.0);
        let _ = remove(&journal(&self.0));
    }
}

/// Les copies à effacer : l'ordre donné n'a pas d'importance.
fn outdated(ids: &[BackupId], zone: &TimeZone) -> Vec<BackupId> {
    let sorted = |kind| {
        let mut all: Vec<_> = ids.iter().copied().filter(|id| id.kind == kind).collect();
        all.sort();
        all
    };
    let nights = sorted(Kind::Nightly);
    let mut weeks: Vec<(jiff::civil::ISOWeekDate, BackupId)> = Vec::new();
    for &id in &nights {
        let day = id.day(zone).iso_week_date();
        if weeks.last().is_none_or(|(known, _)| (known.year(), known.week()) != (day.year(), day.week())) {
            weeks.push((day, id));
        }
    }
    let weekly: Vec<_> = weeks.iter().rev().take(WEEKS).map(|(_, id)| *id).collect();
    let safety = [Kind::Before, Kind::Update].map(sorted);
    let old = nights.iter().rev().skip(NIGHTS).filter(|id| !weekly.contains(id));
    old.chain(safety.iter().flat_map(|all| all.iter().rev().skip(BEFORE))).copied().collect()
}

/// Il est l'heure, et rien n'a encore été copié aujourd'hui.
fn is_due(ids: &[BackupId], now: &ZonedDateTime) -> bool {
    now.hour() >= HOUR && !ids.iter().any(|id| id.kind == Kind::Nightly && id.day(now.time_zone()) == now.date())
}

impl Backups {
    /// Les copies des données `data`, gardées dans le dossier `folder`.
    pub fn new(data: PathBuf, folder: PathBuf) -> Self {
        let (working, problem, restored) = Default::default();
        Self { data, folder, working, problem, restored }
    }

    fn path(&self, id: BackupId) -> PathBuf {
        self.folder.join(format!("{id}.db"))
    }

    fn part(&self) -> std::io::Result<Part> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            // Une copie contient les mots de passe hachés.
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.folder)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&self.folder)?;
        Part::new(self.folder.join("part.db"))
    }

    fn ids(&self) -> std::io::Result<Vec<BackupId>> {
        let folder = match std::fs::read_dir(&self.folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            folder => folder?,
        };
        let mut ids = Vec::new();
        for file in folder {
            let name = file?.file_name();
            ids.extend(name.to_str().and_then(|name| BackupId::read(name.strip_suffix(".db")?)));
        }
        Ok(ids)
    }

    /// Garde un fichier vérifié sous un nouveau nom.
    fn add(&self, part: Part, kind: Kind) -> Result<BackupId, BackupError> {
        let mut time = Timestamp::now().round(Unit::Second).unwrap_or_default();
        let id = loop {
            let id = BackupId { at: TimeZone::UTC.to_datetime(time), kind };
            if !self.path(id).exists() {
                break id;
            }
            time += Duration::from_secs(1);
        };
        part.keep(&self.path(id))?;
        for id in outdated(&self.ids()?, &TimeZone::system()) {
            remove(&self.path(id))?;
        }
        Ok(id)
    }

    fn copy(&self, kind: Kind) -> Result<BackupId, BackupError> {
        let part = self.part()?;
        {
            // Une autre connexion : la maison continue d'écrire pendant ce temps.
            let source = Connection::open_with_flags(&self.data, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut copy = Connection::open(&part.0)?;
            Backup::new(&source, &mut copy)?.run_to_completion(PAGES, PAUSE, None)?;
            // Une copie volée n'ouvre aucune session.
            copy.execute("DELETE FROM session", [])?;
        }
        verify(&part.0)?;
        self.add(part, kind)
    }

    /// Garde la maison telle quelle si cette version va changer son format.
    ///
    /// À appeler avant d'ouvrir les données. Sans cette copie, revenir à la
    /// version d'avant perdrait la maison : mieux vaut ne pas démarrer.
    pub fn keep_before_update(&self) -> Result<bool, Box<dyn Error + Send + Sync>> {
        if !self.data.is_file() {
            return Ok(false);
        }
        // Une coupure a pu laisser une écriture à annuler : il faut pouvoir écrire.
        let source = Connection::open(&self.data)?;
        let version: i64 = match source.query_row("PRAGMA user_version", [], |row| row.get(0)) {
            // `Store::open` explique quoi faire d'un fichier abîmé.
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::NotADatabase) => return Ok(false),
            version => version?,
        };
        if !(1..VERSION).contains(&version) {
            return Ok(false);
        }
        let part = self.part()?;
        {
            let mut copy = Connection::open(&part.0)?;
            Backup::new(&source, &mut copy)?.run_to_completion(PAGES, Duration::ZERO, None)?;
            copy.execute("DELETE FROM session", [])?;
            let state: String = copy.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
            if state != "ok" {
                return Err("les données de la maison sont abîmées, elles ne changent pas de format".into());
            }
        }
        let id = self.add(part, Kind::Update)?;
        tracing::info!(%id, "maison copiée avant de passer au nouveau format");
        Ok(true)
    }

    fn prepare(&self, id: BackupId) -> Result<(), BackupError> {
        let mut chosen = match File::open(self.path(id)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Err(BackupError::Unknown),
            file => file?,
        };
        let part = Part::new(self.data.with_extension("restore-part"))?;
        std::io::copy(&mut chosen, &mut private_file(&part.0)?)?;
        verify(&part.0)?;
        // Pour revenir en arrière si ce n'était pas la bonne.
        self.copy(Kind::Before)?;
        Ok(part.keep(&waiting(&self.data))?)
    }

    /// Comme `run`, mais seul. Une demande abandonnée en route se termine quand
    /// même avant la suivante.
    async fn run_alone<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T, BackupError> + Send + 'static,
    ) -> Result<T, BackupError> {
        let working = Arc::clone(&self.working).lock_owned().await;
        self.run(move |backups| {
            let _working = working;
            work(backups)
        })
        .await
    }

    async fn run<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T, BackupError> + Send + 'static,
    ) -> Result<T, BackupError> {
        let backups = Arc::clone(self);
        tokio::task::spawn_blocking(move || work(&backups)).await.unwrap_or(Err(BackupError::Interrupted))
    }

    /// Les copies, de la plus récente à la plus ancienne.
    pub(crate) async fn list(self: &Arc<Self>) -> Result<Listed, BackupError> {
        self.run(|backups| {
            let mut ids = backups.ids()?;
            ids.sort_by(|a, b| b.cmp(a));
            let known = ids.into_iter().filter_map(|id| {
                // Effacée entre-temps, elle n'est plus à montrer.
                let size = std::fs::metadata(backups.path(id)).ok()?.len();
                Some(Known { id: id.to_string(), kind: id.kind, at_ms: id.time().as_millisecond(), size })
            });
            let problem = backups.problem.lock().unwrap_or_else(PoisonError::into_inner).clone();
            Ok(Listed { backups: known.collect(), problem })
        })
        .await
    }

    /// Copie la maison maintenant.
    pub(crate) async fn create(self: &Arc<Self>, kind: Kind) -> Result<BackupId, BackupError> {
        self.run_alone(move |backups| {
            let result = backups.copy(kind);
            if kind == Kind::Nightly || result.is_ok() {
                *backups.problem.lock().unwrap_or_else(PoisonError::into_inner) =
                    result.as_ref().err().map(ToString::to_string);
            }
            result
        })
        .await
    }

    /// Reçoit un fichier et le garde s'il est une vraie copie.
    pub(crate) async fn import(self: &Arc<Self>, body: Body) -> Result<BackupId, BackupError> {
        let working = Arc::clone(&self.working).lock_owned().await;
        let part = self.run(|backups| Ok(backups.part()?)).await?;
        let mut file = tokio::fs::OpenOptions::new().append(true).open(&part.0).await?;
        let mut chunks = body.into_data_stream();
        let mut size = 0;
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| BackupError::Incomplete)?;
            size += chunk.len() as u64;
            if size > MAX_IMPORT {
                return Err(BackupError::TooBig);
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);
        self.run(move |backups| {
            let _working = working;
            verify(&part.0)?;
            Connection::open(&part.0)?.execute("DELETE FROM session", [])?;
            backups.add(part, Kind::Imported)
        })
        .await
    }

    pub(crate) async fn delete(self: &Arc<Self>, id: BackupId) -> Result<(), BackupError> {
        self.run_alone(move |backups| match std::fs::remove_file(backups.path(id)) {
            Err(error) if error.kind() == ErrorKind::NotFound => Err(BackupError::Unknown),
            result => Ok(result?),
        })
        .await
    }

    /// Le fichier d'une copie.
    pub(crate) fn file(&self, id: BackupId) -> Result<PathBuf, BackupError> {
        let path = self.path(id);
        if path.is_file() { Ok(path) } else { Err(BackupError::Unknown) }
    }

    /// Prépare le retour à cette copie, puis demande le redémarrage.
    pub(crate) async fn restore(self: &Arc<Self>, id: BackupId) -> Result<(), BackupError> {
        let waiting = Arc::clone(self);
        self.run_alone(move |backups| {
            backups.prepare(id)?;
            tracing::info!(%id, "restauration demandée, redémarrage");
            // Même si la personne n'attend plus la réponse.
            tokio::runtime::Handle::current().spawn(async move {
                sleep(FAREWELL).await;
                waiting.restored.notify_one();
            });
            Ok(())
        })
        .await
    }

    /// Attend qu'une copie soit prête à remplacer la maison.
    pub async fn restored(&self) {
        self.restored.notified().await;
    }
}

/// Fait une copie chaque nuit, tant que la maison existe. Une machine éteinte la
/// nuit la fait à son démarrage.
pub async fn back_up_nightly(backups: Weak<Backups>) {
    sleep(SETTLE).await;
    loop {
        let Some(backups) = backups.upgrade() else { return };
        let due = backups.run(|backups| Ok(is_due(&backups.ids()?, &ZonedDateTime::now()))).await;
        let result = match due {
            Ok(true) => backups.create(Kind::Nightly).await.map(|id| tracing::info!(%id, "maison copiée")),
            due => due.map(|_| ()),
        };
        if let Err(error) = result {
            tracing::error!(%error, "copie de la nuit impossible, nouvel essai dans dix minutes");
        }
        drop(backups);
        sleep(CHECK).await;
    }
}

#[cfg(test)]
mod tests {
    use rusty_home_model::Plan;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("rusty-home-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn backups(&self) -> (PathBuf, Arc<Backups>) {
            let data = self.0.join("maison.db");
            (data.clone(), Arc::new(Backups::new(data, self.0.join("copies"))))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn plan() -> Plan {
        serde_json::from_str(r#"{"floors": [], "placements": {}}"#).unwrap()
    }

    fn id(text: &str) -> BackupId {
        BackupId::read(text).unwrap()
    }

    #[test]
    fn only_exact_names_are_read() {
        assert_eq!(id("20261230-030012-nightly").to_string(), "20261230-030012-nightly");
        for wrong in ["", "nightly", "20261230-030012", "20261330-030012-manual", "../20261230-030012-manual"] {
            assert_eq!(BackupId::read(wrong), None, "{wrong}");
        }
        assert_eq!(BackupId::read("20261230-030012-autre"), None);
        assert_eq!(BackupId::read(" 20261230-030012-manual"), None);
    }

    #[test]
    fn a_new_format_leaves_the_old_home_aside() {
        let folder = Folder::new("format");
        let (data, backups) = folder.backups();
        assert!(!backups.keep_before_update().unwrap());
        drop(Store::open(&data).unwrap());
        assert!(!backups.keep_before_update().unwrap(), "rien ne change");
        let version = |path: &Path| -> i64 {
            Connection::open(path).unwrap().query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap()
        };
        Connection::open(&data).unwrap().pragma_update(None, "user_version", VERSION - 1).unwrap();
        assert!(backups.keep_before_update().unwrap());
        let [kept] = backups.ids().unwrap()[..] else { panic!("une seule copie") };
        assert_eq!((kept.kind, version(&backups.path(kept))), (Kind::Update, VERSION - 1));
    }

    #[test]
    fn a_night_is_copied_once() {
        let at = |text: &str| text.parse::<ZonedDateTime>().unwrap();
        // 3 h à Montréal est 8 h en temps universel.
        let known = [id("20261229-080000-nightly"), id("20261230-010000-manual")];
        assert!(!is_due(&known, &at("2026-12-29T23:00:00[America/Montreal]")));
        assert!(!is_due(&known, &at("2026-12-30T02:59:00[America/Montreal]")));
        assert!(is_due(&known, &at("2026-12-30T03:00:00[America/Montreal]")));
        assert!(is_due(&[], &at("2026-12-30T15:00:00[America/Montreal]")));
    }

    #[test]
    fn old_nights_leave_one_copy_a_week() {
        let mut kept: Vec<BackupId> = vec![id("20250101-000000-manual"), id("20250102-000000-imported")];
        kept.extend((1..=5).map(|n| id(&format!("2025010{n}-000000-before"))));
        let mut day: Date = "2026-09-01".parse().unwrap();
        for _ in 0..100 {
            kept.push(BackupId { at: day.at(3, 0, 0, 0), kind: Kind::Nightly });
            for old in outdated(&kept, &TimeZone::UTC) {
                kept.retain(|id| *id != old);
            }
            day = day.tomorrow().unwrap();
        }
        let count = |kind| kept.iter().filter(|id| id.kind == kind).count();
        assert_eq!((count(Kind::Manual), count(Kind::Imported), count(Kind::Before)), (1, 1, 3));
        // La dernière nuit est le 9 décembre, un mercredi.
        let nights: Vec<_> =
            kept.iter().filter(|id| id.kind == Kind::Nightly).map(|id| id.at.strftime("%m%d").to_string()).collect();
        let expected = ["1109", "1116", "1123", "1130", "1203", "1204", "1205", "1206", "1207", "1208", "1209"];
        assert_eq!(nights, expected);
    }

    #[tokio::test]
    async fn a_copy_brings_the_home_back() {
        let folder = Folder::new("restore");
        let (data, backups) = folder.backups();
        let store = Arc::new(Store::open(&data).unwrap());
        store.save_plan(1, &plan()).await.unwrap();
        store
            .connection()
            .execute_batch(
                "INSERT INTO account VALUES (1, 'Alice', 'x', 'admin', 1); INSERT INTO session VALUES (x'01', 1, 0);",
            )
            .unwrap();
        let first = backups.create(Kind::Manual).await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&backups.folder), mode(&backups.path(first))), (0o700, 0o600));
        }
        store.save_plan(2, &plan()).await.unwrap();
        // Une seconde copie dans la même seconde garde un autre nom.
        assert_ne!(backups.create(Kind::Manual).await.unwrap(), first);

        assert!(!finish_restore(&data).unwrap());
        backups.restore(first).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), backups.restored()).await.unwrap();
        // Rien ne change avant le redémarrage, et un journal resté là est écarté.
        assert_eq!(store.plan().unwrap().unwrap().0, 2);
        drop(store);
        std::fs::write(journal(&data), "reste").unwrap();
        assert!(finish_restore(&data).unwrap());
        assert!(!journal(&data).exists());
        let store = Store::open(&data).unwrap();
        assert_eq!(store.plan().unwrap().unwrap().0, 1);
        let count = |table: &str| -> i64 {
            store.connection().query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0)).unwrap()
        };
        assert_eq!((count("account"), count("session")), (1, 0));

        // L'état d'avant est gardé, pour y revenir.
        let listed = backups.list().await.unwrap();
        let before = listed.backups.iter().find(|known| known.kind == Kind::Before).unwrap();
        backups.restore(id(&before.id)).await.unwrap();
        drop(store);
        assert!(finish_restore(&data).unwrap());
        assert_eq!(Store::open(&data).unwrap().plan().unwrap().unwrap().0, 2);
        backups.delete(first).await.unwrap();
        assert!(matches!(backups.delete(first).await, Err(BackupError::Unknown)));
        assert!(matches!(backups.restore(first).await, Err(BackupError::Unknown)));
    }

    #[tokio::test]
    async fn only_a_real_copy_is_imported() {
        let folder = Folder::new("import");
        let (data, backups) = folder.backups();
        Arc::new(Store::open(&data).unwrap()).save_plan(7, &plan()).await.unwrap();
        let copy = backups.create(Kind::Manual).await.unwrap();
        let bytes = std::fs::read(backups.path(copy)).unwrap();
        let imported = backups.import(Body::from(bytes.clone())).await.unwrap();
        assert_eq!(imported.kind, Kind::Imported);

        let changed = |change: &str| {
            let path = folder.0.join("autre.db");
            std::fs::write(&path, &bytes).unwrap();
            Connection::open(&path).unwrap().execute_batch(change).unwrap();
            Body::from(std::fs::read(path).unwrap())
        };
        let mut broken = bytes.clone();
        let middle = broken.len() / 2;
        broken[middle..].fill(0xff);
        for wrong in [
            Body::empty(),
            Body::from("bonjour"),
            Body::from(broken),
            Body::from(bytes[..middle].to_vec()),
            changed("PRAGMA user_version = 0"),
            changed("DROP TABLE energy"),
            changed("CREATE TRIGGER t AFTER INSERT ON account BEGIN DELETE FROM plan; END"),
            changed("UPDATE plan SET data = 'x'"),
        ] {
            assert!(matches!(backups.import(wrong).await, Err(BackupError::Invalid)));
        }
        assert!(matches!(backups.import(changed("PRAGMA user_version = 99")).await, Err(BackupError::Newer)));
        // Rien ne traîne après un refus.
        assert_eq!(std::fs::read_dir(&backups.folder).unwrap().count(), 2);
    }

    #[tokio::test]
    async fn a_failed_night_is_told() {
        let folder = Folder::new("nuit");
        let (data, backups) = folder.backups();
        assert!(backups.create(Kind::Nightly).await.is_err());
        assert!(backups.list().await.unwrap().problem.is_some());
        drop(Store::open(&data).unwrap());
        backups.create(Kind::Nightly).await.unwrap();
        assert!(backups.list().await.unwrap().problem.is_none());
    }
}
