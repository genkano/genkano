//! Crée la clé d'un auteur et signe ses extensions.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use rusty_home_extension::{Manifest, SigningKey};

const USAGE: &str = "Usage :
  sign-extension new-key CLÉ          crée une clé secrète dans un nouveau fichier
  sign-extension sign CLÉ PROGRAMME   signe un programme .wasm sur place";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let done = match arguments[..] {
        ["new-key", key] => new_key(key.as_ref()),
        ["sign", key, program] => sign(key.as_ref(), program.as_ref()),
        _ => Err(USAGE.into()),
    };
    match done {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn new_key(path: &Path) -> Result<String, String> {
    let written = SigningKey::generate().ok_or("la clé n'a pas pu être créée")?;
    let author = SigningKey::read(&written).and_then(|key| key.author()).ok_or("la clé n'a pas pu être relue")?;
    let mut options = OpenOptions::new();
    // Une clé perdue ne se refait pas : un fichier existant n'est jamais remplacé.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let unwritten = |error| format!("{} : {error}", path.display());
    options.open(path).and_then(|mut file| file.write_all(&written)).map_err(unwritten)?;
    Ok(format!(
        "Clé créée. Garde ce fichier secret et fais-en une copie : sans lui, tes extensions ne se mettent plus à jour.\n\
         Ton empreinte : {author}"
    ))
}

fn sign(key: &Path, program: &Path) -> Result<String, String> {
    let read = |path: &Path| fs::read(path).map_err(|error| format!("{} : {error}", path.display()));
    let key = SigningKey::read(&read(key)?).ok_or("ce fichier n'est pas une clé de sign-extension")?;
    let author = key.author().ok_or("cette clé n'est pas valable")?;
    let content = read(program)?;
    let manifest = Manifest::within(&content).map_err(|error| format!("programme refusé : {error}"))?;
    fs::write(program, key.sign(&content)).map_err(|error| format!("{} : {error}", program.display()))?;
    Ok(format!("{} {} est signée. Empreinte : {author}", manifest.name(), manifest.version()))
}
