//! L'extension d'essai, aussi utilisée par les essais du serveur.
// Chaque essai n'utilise qu'une partie de ce fichier.
#![allow(clippy::unwrap_used, dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Compile l'extension d'essai une fois.
pub fn guest() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT.get_or_init(|| built("crates/extension/tests/guest", "guest")).clone()
}

/// Compile une extension de ce dépôt.
pub fn built(folder: &str, name: &str) -> Vec<u8> {
    std::fs::read(compiled(folder, &[]).join(format!("{name}.wasm"))).unwrap()
}

/// Compile une extension qui accepte un service simulé sur cette machine.
pub fn built_simulated(folder: &str, name: &str) -> Vec<u8> {
    std::fs::read(compiled(folder, &["--features", "simulated"]).join(format!("{name}.wasm"))).unwrap()
}

/// Compile un dossier d'extensions et rend celui de leurs programmes.
fn compiled(folder: &str, packages: &[&str]) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target/guest");
    let done = Command::new(env!("CARGO"))
        .args(["build", "--release", "--locked", "--quiet", "--target", "wasm32-wasip2", "--target-dir"])
        .arg(&target)
        .args(packages)
        .current_dir(root.join(folder))
        .status()
        .unwrap();
    assert!(done.success(), "installe la cible : rustup target add wasm32-wasip2");
    target.join("wasm32-wasip2/release")
}

/// Compile les extensions livrées et rend le dossier où elles se trouvent.
pub fn shipped() -> PathBuf {
    compiled(
        "extensions",
        &[
            "-p",
            "zigbee",
            "-p",
            "matter",
            "-p",
            "esphome",
            "-p",
            "automation",
            "-p",
            "energy",
            "-p",
            "history",
            "-p",
            "cloudflare",
        ],
    )
}

/// Le même programme, avec un autre texte de même longueur.
pub fn replaced(program: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut program = program.to_vec();
    while let Some(at) = program.windows(from.len()).position(|part| part == from.as_bytes()) {
        program[at..at + to.len()].copy_from_slice(to.as_bytes());
    }
    program
}
