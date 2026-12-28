//! Affiche la maison simulée ou ses événements, en JSON.

use std::error::Error;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use rusty_home_sim::SimulatedHome;

const USAGE: &str = "Usage :
  rusty-home-sim maison             affiche le plan, les appareils et leurs valeurs
  rusty-home-sim evenements [N]     affiche N événements, un par ligne (20 par défaut)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["maison"] => print_home(),
        ["evenements"] => print_events(20),
        ["evenements", count] => match count.parse() {
            Ok(count) => print_events(count),
            Err(_) => return usage(),
        },
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // Le lecteur a fermé le tube, comme avec `| head`.
        Err(error) if is_broken_pipe(error.as_ref()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Erreur : {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn is_broken_pipe(error: &(dyn Error + 'static)) -> bool {
    let kind = error
        .downcast_ref::<io::Error>()
        .map(io::Error::kind)
        .or_else(|| error.downcast_ref::<serde_json::Error>().and_then(serde_json::Error::io_error_kind));
    kind == Some(io::ErrorKind::BrokenPipe)
}

fn simulation() -> Result<SimulatedHome, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    SimulatedHome::new(1, u64::try_from(now)?)
}

fn print_home() -> Result<(), Box<dyn Error>> {
    let mut out = BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, &simulation()?.snapshot())?;
    writeln!(out)?;
    Ok(out.flush()?)
}

fn print_events(count: usize) -> Result<(), Box<dyn Error>> {
    let mut simulation = simulation()?;
    let mut out = BufWriter::new(io::stdout().lock());
    let mut printed = 0;
    while printed < count {
        if let Some(event) = simulation.tick(250) {
            serde_json::to_writer(&mut out, &event)?;
            writeln!(out)?;
            printed += 1;
        }
    }
    Ok(out.flush()?)
}
