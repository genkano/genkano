use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use wasmtime::component::Component;
use wasmtime::{Cache, CacheConfig, Config, Engine};

use crate::LoadError;
use crate::runtime::incompatible;

/// La place des extensions compilées sur le disque.
const MAX_SIZE: u64 = 64 * 1024 * 1024;
/// Au-delà, les marques les plus anciennes ne servent sans doute plus.
const MAX_MARKS: usize = 200;

/// Garde les extensions compilées : elles redémarrent en quelques millisecondes.
#[derive(Debug, Clone)]
pub struct Kept {
    /// Un chemin absolu. Ce dossier contient du code exécuté sans autre
    /// contrôle : seul le serveur doit pouvoir y écrire.
    pub folder: PathBuf,
    /// Le programme et les premiers arguments qui mènent à [`compile`]. Le
    /// compilateur occupe une vingtaine de mégaoctets, rendus quand ce
    /// programme se ferme.
    pub compiler: Option<(PathBuf, String)>,
}

/// Compile une extension et la garde dans ce dossier, sans la lancer.
pub fn compile(folder: PathBuf, program: &[u8]) -> Result<(), LoadError> {
    let engine = engine(Some(&Kept { folder, compiler: None }))?;
    Component::from_binary(&engine, program).map(drop).map_err(incompatible)
}

/// Le moteur est réglé de la même façon ici et dans le programme qui compile :
/// sinon ce qu'il garde ne servirait pas.
pub(crate) fn engine(kept: Option<&Kept>) -> Result<Engine, LoadError> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    if let Some(Kept { folder, .. }) = kept {
        let mut cache = CacheConfig::new();
        cache.with_directory(folder.join("code")).with_files_total_size_soft_limit(MAX_SIZE);
        config.cache(Some(Cache::new(cache).map_err(incompatible)?));
    }
    Engine::new(&config).map_err(incompatible)
}

impl Kept {
    /// Fait compiler une extension encore inconnue par un autre programme. Sans
    /// lui, elle sera compilée ici : seule la mémoire y perd.
    pub(crate) fn prepare(&self, program: &[u8]) {
        let Some((compiler, argument)) = &self.compiler else { return };
        let marks = self.folder.join("known");
        let mark = marks.join(name(compiler, program));
        if mark.exists() {
            return;
        }
        match run(compiler, argument, &self.folder, program) {
            Ok(true) => {
                if fs::read_dir(&marks).is_ok_and(|marks| marks.count() >= MAX_MARKS) {
                    let _ = fs::remove_dir_all(&marks);
                }
                let _ = fs::create_dir_all(&marks).and_then(|()| fs::write(mark, ""));
            }
            // Une extension refusée le sera aussi ici, avec son explication.
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "extension compilée dans le serveur, qui prendra plus de mémoire"),
        }
    }
}

fn run(compiler: &Path, argument: &str, folder: &Path, program: &[u8]) -> std::io::Result<bool> {
    // Le mot de passe du courtier est dans l'environnement du serveur.
    let mut child = Command::new(compiler)
        .env_clear()
        .arg(argument)
        .arg(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().map_or(Ok(()), |mut input| input.write_all(program));
    let status = child.wait()?;
    written.map(|()| status.success())
}

/// Une nouvelle version du serveur compile de nouveau.
fn name(compiler: &Path, program: &[u8]) -> String {
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    if let Ok(file) = fs::metadata(compiler) {
        let changed = file.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        hash.update(&file.len().to_le_bytes());
        hash.update(&changed.as_nanos().to_le_bytes());
    }
    hash.update(program);
    hash.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}
