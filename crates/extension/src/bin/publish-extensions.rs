//! Prépare le magasin : ajoute au catalogue les extensions qui ont changé de version.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use rusty_home_extension::{Offer, Runtime, publish};

const USAGE: &str = "Usage : publish-extensions CATALOGUE DOSSIER PROGRAMMES…

  Lit le catalogue publié, vide au premier usage. Écrit dans le dossier le
  nouveau catalogue et les programmes à publier avec lui.";

#[tokio::main]
async fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let done = match &arguments[..] {
        [catalog, folder, programs @ ..] if !programs.is_empty() => {
            prepare(catalog.as_ref(), folder.as_ref(), programs).await
        }
        _ => Err(USAGE.into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

async fn prepare(catalog: &Path, folder: &Path, programs: &[String]) -> Result<(), String> {
    let read = |path: &Path| fs::read(path).map_err(|error| format!("{} : {error}", path.display()));
    let published = match read(catalog)? {
        empty if empty.is_empty() => br#"{"extensions":[]}"#.to_vec(),
        published => published,
    };
    // La même vérification que dans une maison : un programme refusé n'est pas publié.
    let runtime = Runtime::new(None).map_err(|error| error.to_string())?;
    let mut offers = Vec::new();
    let mut contents = Vec::new();
    for path in programs {
        let program = read(path.as_ref())?;
        runtime.load(program.clone()).await.map_err(|error| format!("{path} : {error}"))?;
        offers.push(Offer::of(&program).map_err(|error| format!("{path} : {error}"))?);
        contents.push(program);
    }
    let (written, fresh) =
        publish(&published, offers.clone()).map_err(|error| format!("{} : {error}", catalog.display()))?;
    let write = |name: &str, content: &[u8]| {
        let path = folder.join(name);
        fs::write(&path, content).map_err(|error| format!("{} : {error}", path.display()))
    };
    fs::create_dir_all(folder).map_err(|error| format!("{} : {error}", folder.display()))?;
    for (offer, program) in offers.iter().zip(&contents) {
        let new = fresh.contains(offer);
        if new {
            write(&offer.file(), program)?;
        }
        let (name, version) = (offer.manifest().name(), offer.manifest().version());
        println!("{name} {version} : {}", if new { "à publier" } else { "déjà dans le magasin" });
    }
    write("catalog.json", &written)
}
