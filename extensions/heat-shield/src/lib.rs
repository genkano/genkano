//! Ferme les volets les jours de forte chaleur, d'après la météo.

use rusty_home_kit::{Command, Device, Event, Extension, State, extension, home, log, network, save, saved, wake_in};
use serde::Deserialize;

/// La journée est chaude à partir de ce maximum annoncé, en degrés.
const HOT: f64 = 28.0;
/// Fermer plus tôt priverait la maison de la fraîcheur du matin.
const WARM: f64 = 24.0;
/// Un reste d'ouverture laisse passer un peu de jour.
const SHADE: u8 = 10;
/// Au démarrage, les volets mettent un instant à annoncer leur position.
const SETTLING: u32 = 60;
const HALF_HOUR: u32 = 30 * 60;

struct HeatShield {
    /// Le dernier jour où les volets ont été fermés. Une personne peut les
    /// rouvrir : ils ne se referment pas avant le lendemain.
    done: String,
}

extension!(HeatShield, "manifest.json");

impl Extension for HeatShield {
    fn start() -> Result<Self, String> {
        let done = String::from_utf8(saved()).unwrap_or_default();
        wake_in(SETTLING);
        Ok(Self { done })
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Timer => ask(),
            Event::Answered(answer) => match answer.response {
                Ok(response) if response.status == 200 => match serde_json::from_slice(&response.body) {
                    Ok(weather) => self.follow(&weather),
                    Err(error) => log::warning(&format!("Météo illisible : {error}")),
                },
                Ok(response) => log::warning(&format!("Météo refusée, code {}", response.status)),
                Err(failure) => log::warning(&format!("Météo injoignable : {failure:?}")),
            },
            _ => {}
        }
    }
}

/// Demande la météo, maintenant et dans une demi-heure.
fn ask() {
    wake_in(HALF_HOUR);
    let Some(home::Coordinates { latitude, longitude }) = home::place() else {
        return log::warning("Règle l'endroit de la maison pour connaître sa météo");
    };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={latitude:.1}&longitude={longitude:.1}\
         &current=temperature_2m,is_day&daily=temperature_2m_max&timezone=auto&forecast_days=1"
    );
    if let Err(refusal) = network::get(&url) {
        log::warning(&format!("Demande de météo refusée : {refusal:?}"));
    }
}

impl HeatShield {
    fn follow(&mut self, weather: &Weather) {
        let Some(today) = weather.hot_day().filter(|today| *today != self.done) else { return };
        let covers: Vec<_> = home::devices().into_iter().filter_map(|cover| Some((position(&cover)?, cover))).collect();
        if covers.is_empty() {
            return log::warning("Aucun volet n'a encore annoncé sa position");
        }
        self.done = today.to_owned();
        if !save(self.done.as_bytes()) {
            log::error("La fermeture du jour n'a pas pu être notée");
        }
        log::info(&format!("Forte chaleur le {today} : fermeture des volets"));
        for (_, cover) in covers.iter().filter(|(position, _)| *position > SHADE) {
            if let Err(refusal) = home::send(&cover.id, Command::SetCoverPosition(SHADE)) {
                log::warning(&format!("{} : commande refusée, {refusal:?}", cover.name));
            }
        }
    }
}

/// La position d'un volet, si elle est connue.
fn position(cover: &Device) -> Option<u8> {
    home::states(&cover.id).into_iter().find_map(|state| match state {
        State::CoverPosition(position) => Some(position),
        _ => None,
    })
}

/// La part utile de la réponse d'Open-Meteo.
#[derive(Debug, Deserialize)]
struct Weather {
    current: Current,
    daily: Daily,
}

#[derive(Debug, Deserialize)]
struct Current {
    temperature_2m: f64,
    is_day: u8,
}

#[derive(Debug, Deserialize)]
struct Daily {
    time: Vec<String>,
    temperature_2m_max: Vec<f64>,
}

impl Weather {
    /// Le jour, si c'est le moment de fermer.
    fn hot_day(&self) -> Option<&str> {
        let max = *self.daily.temperature_2m_max.first()?;
        let now = self.current.temperature_2m;
        let hot = self.current.is_day == 1 && max >= HOT && now >= WARM;
        self.daily.time.first().map(String::as_str).filter(|_| hot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(now: f64, is_day: u8, max: f64) -> Option<String> {
        let written = format!(
            r#"{{"latitude":48.9,"current_units":{{"temperature_2m":"°C"}},
                "current":{{"time":"2027-07-14T11:30","interval":900,"temperature_2m":{now},"is_day":{is_day}}},
                "daily":{{"time":["2027-07-14"],"temperature_2m_max":[{max}]}}}}"#
        );
        serde_json::from_str::<Weather>(&written).unwrap().hot_day().map(str::to_owned)
    }

    #[test]
    fn only_a_hot_day_already_warm_closes() {
        assert_eq!(day(25.0, 1, 33.0).as_deref(), Some("2027-07-14"));
        assert_eq!(day(19.0, 1, 33.0), None);
        assert_eq!(day(25.0, 1, 27.0), None);
        assert_eq!(day(25.0, 0, 33.0), None);
    }
}
