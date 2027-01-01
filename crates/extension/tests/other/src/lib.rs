//! Une extension faite pour une autre version de Genkano. Le geste choisit la question.

use genkano::extension::home::{Refusal, devices, send, states};
use genkano::extension::types::{Command, State};

wit_bindgen::generate!({ path: "wit" });

/// Sa fiche, lue par l'hôte sans exécuter le programme.
#[unsafe(link_section = "genkano:manifest")]
#[used]
static MANIFEST: [u8; include_bytes!("../manifest.json").len()] = *include_bytes!("../manifest.json");

struct Trial;

fn answer(value: usize) {
    send("answer", &Command::SetBrightness(value as u8)).unwrap();
}

impl Guest for Trial {
    fn start() -> Result<(), String> {
        Ok(())
    }

    fn handle(event: Event) {
        match event {
            Event::Teleported(_) => answer(99),
            Event::StateChanged(change) => match change.state {
                State::Temperature(value) => answer(value as usize / 10),
                State::Teleport(_) => answer(98),
            },
            Event::Pressed(press) => match press.action.as_str() {
                "devices" => answer(devices().iter().filter(|device| device.mood.is_none()).count()),
                "capabilities" => answer(devices().iter().map(|device| device.capabilities.len()).sum()),
                "states" => answer(states("sensor").len()),
                "refusals" => {
                    let refused =
                        [send("absent", &Command::SetBrightness(1)), send("answer", &Command::SetBrightness(140))];
                    answer(usize::from(refused == [Err(Refusal::UnknownDevice), Err(Refusal::Other)]));
                }
                "teleport" => {
                    let _ = send("lamp", &Command::SetTeleport("Mars".into()));
                }
                _ => {}
            },
        }
    }
}

export!(Trial);
