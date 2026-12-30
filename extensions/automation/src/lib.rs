//! Les automatisations de Rusty Home. Cette extension est livrée avec lui.
//!
//! Le moteur est dans `crates/automation`, sans horloge ni WebAssembly : ce
//! fichier lui donne l'heure et le relie à la maison.

use std::time::Instant;

use rusty_home_automation::{News, Now, Output, Pilot};
use rusty_home_kit::{Event, Extension, automation, extension, log};

struct Automations {
    pilot: Pilot,
    origin: Instant,
    /// Le réveil déjà demandé.
    wake: Option<u64>,
}

extension!(Automations, "manifest.json");

impl Extension for Automations {
    fn start() -> Result<Self, String> {
        Ok(Self { pilot: Pilot::default(), origin: Instant::now(), wake: None })
    }

    fn handle(&mut self, event: Event) {
        let now = self.now();
        let outputs = match event {
            Event::Automation(news) => match serde_json::from_str::<News>(&news) {
                Ok(news) => self.pilot.hear(news, now),
                Err(error) => return log::error(&format!("nouvelle illisible : {error}")),
            },
            Event::Timer => {
                self.wake = None;
                self.pilot.tick(now)
            }
            _ => return,
        };
        outputs.into_iter().for_each(tell);
        let next = self.pilot.next_wake();
        if let Some(at) = next.filter(|_| next != self.wake) {
            let left = at.saturating_sub(self.now().ms);
            automation::wake_in_ms(u32::try_from(left).unwrap_or(u32::MAX));
        }
        self.wake = next;
    }
}

impl Automations {
    fn now(&self) -> Now {
        let ms = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        Now { ms, wall: jiff::Timestamp::now() }
    }
}

fn tell(output: Output) {
    let wish = match output {
        Output::Wish(wish) => wish,
        Output::Warning(warning) => return log::warning(&warning),
    };
    let told = serde_json::to_string(&wish).map(|wish| automation::tell(&wish));
    match told {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => log::error(&format!("demande refusée : {refusal:?}")),
        Err(error) => log::error(&format!("demande impossible à écrire : {error}")),
    }
}
