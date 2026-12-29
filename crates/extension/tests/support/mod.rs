//! L'extension d'essai, aussi utilisée par les essais du serveur.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

/// Compile l'extension d'essai une fois.
pub fn guest() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    let build = || {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../extension/tests/guest");
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/guest");
        let done = Command::new(env!("CARGO"))
            .args(["build", "--release", "--locked", "--quiet", "--target", "wasm32-wasip2", "--target-dir"])
            .arg(&target)
            .current_dir(source)
            .status()
            .unwrap();
        assert!(done.success(), "installe la cible : rustup target add wasm32-wasip2");
        std::fs::read(target.join("wasm32-wasip2/release/guest.wasm")).unwrap()
    };
    BUILT.get_or_init(build).clone()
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
