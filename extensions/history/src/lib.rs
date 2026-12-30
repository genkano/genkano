//! L'écran Historique. Cette extension est livrée avec Rusty Home.

use rusty_home_kit::screens::{
    self, Arrangement, Choice, Content, Control, Curve, Language, One, Page, Point, Removal, Section, Unit, chosen,
    one, set,
};
use rusty_home_kit::{Capability, Device, Event, Extension, State, Visit, extension, history, home, log};

/// Au-delà, les courbes ne se comparent plus d'un coup d'œil.
const MOST: usize = 6;
const FIRST: usize = 4;
/// Entre deux appareils d'un même réglage. Aucun identifiant n'en contient.
const BETWEEN: &str = "\n";
const DAY_S: i64 = 24 * 60 * 60;

/// Une mesure qui a une courbe, son nom dans les réglages et pour la personne.
struct Measure {
    capability: Capability,
    key: &'static str,
    name: &'static str,
    english: &'static str,
    unit: Unit,
}

impl Measure {
    fn named(&self, language: Language) -> &'static str {
        language.say(self.name, self.english)
    }
}

const MEASURES: [Measure; 3] = [
    Measure {
        capability: Capability::Temperature,
        key: "temperature",
        name: "Température",
        english: "Temperature",
        unit: Unit::Temperature,
    },
    Measure {
        capability: Capability::Humidity,
        key: "humidity",
        name: "Humidité",
        english: "Humidity",
        unit: Unit::Humidity,
    },
    Measure {
        capability: Capability::Consumption,
        key: "consumption",
        name: "Consommation",
        english: "Power use",
        unit: Unit::Power,
    },
];

struct History;

extension!(History, "manifest.json");

impl Extension for History {
    fn start() -> Result<Self, String> {
        Ok(Self)
    }

    fn handle(&mut self, event: Event) {
        let Event::Visited(visit) = event else { return };
        if let Err(refusal) = screens::answer(visit.id, &page(&visit)) {
            log::warning(&format!("écran refusé : {refusal:?}"));
        }
    }
}

fn page(visit: &Visit) -> Page {
    let language = Language::of(visit);
    let devices = home::devices();
    let mut page = Page {
        text: Some(
            language
                .say("Compare les mesures de toute la maison.", "Compare measurements across the whole home.")
                .into(),
        ),
        now: None,
        controls: Vec::new(),
        arrangement: Arrangement::Grid,
        sections: Vec::new(),
        note: None,
        settings: Vec::new(),
    };
    let known: Vec<_> = MEASURES.iter().filter(|measure| !measuring(&devices, measure).is_empty()).collect();
    let wanted = chosen(visit, "measure");
    let Some(measure) = known.iter().find(|measure| measure.key == wanted).or(known.first()) else {
        let note = language.say(
            "Aucun appareil ne mesure la température, l’humidité ou la consommation.",
            "No device measures temperature, humidity or power use.",
        );
        page.note = Some(note.into());
        return page;
    };
    let all = measuring(&devices, measure);
    let ids = shown(&all, chosen(visit, measure.key), chosen(visit, "add"), power);
    let (period, length_s, step_s) = period(chosen(visit, "period"));
    let segments = |label: &str, setting: &str, value: &str, options| {
        let (label, setting, value) = (label.into(), setting.into(), Some(value.into()));
        Control::Segments(Choice { label, setting, value, options, also: Vec::new() })
    };
    let kinds = known.iter().map(|measure| one(measure.key, measure.named(language))).collect();
    let periods = vec![
        one("day", language.say("Jour", "Day")),
        one("week", language.say("Semaine", "Week")),
        one("month", language.say("Mois", "Month")),
    ];
    page.controls = vec![
        segments(language.say("Mesure", "Measurement"), "measure", measure.key, kinds),
        segments(language.say("Durée", "Period"), "period", period, periods),
    ];

    let start_s = visit.now_s - length_s;
    let start_s = start_s - start_s.rem_euclid(i64::from(step_s));
    for id in &ids {
        let Some(device) = all.iter().find(|device| device.id == *id) else { continue };
        let title = titled(device);
        let points = history::measures(id, measure.capability, start_s, visit.now_s + 1, step_s);
        let content = match points {
            Err(_) => {
                let text = language.say(
                    "L’historique n’a pas pu être lu. Réessaie dans un instant.",
                    "History could not be read. Try again in a moment.",
                );
                Content::Text(text.into())
            }
            Ok(points) if points.is_empty() => {
                let text = language.say(
                    "Aucune mesure pour l’instant. La première arrive cinq minutes après le démarrage.",
                    "No measurement yet. The first one arrives five minutes after startup.",
                );
                Content::Text(text.into())
            }
            Ok(points) => Content::Curve(Curve {
                label: format!("{}, {title}", measure.named(language)),
                unit: measure.unit,
                start_s,
                end_s: visit.now_s,
                step_s,
                points: points.into_iter().map(drawn).collect(),
            }),
        };
        let without: Vec<_> = ids.iter().filter(|other| *other != id).copied().collect();
        let remove = Removal {
            label: format!("{} {title}", language.say("Retirer", "Remove")),
            settings: vec![set(measure.key, &without.join(BETWEEN))],
        };
        page.sections.push(Section {
            title: Some(title.clone()),
            label: title,
            controls: if without.is_empty() { Vec::new() } else { vec![Control::Remove(remove)] },
            contents: vec![content],
        });
    }

    let others: Vec<_> = all.iter().filter(|device| !ids.contains(&device.id.as_str())).collect();
    if ids.len() >= MOST {
        let note = language.say(
            "Six courbes au plus. Retires-en une pour en voir une autre.",
            "Six curves at most. Remove one to see another.",
        );
        page.note = Some(note.into());
    } else if !others.is_empty() {
        let options = others.into_iter().map(|device| One {
            value: device.id.clone(),
            label: device.name.clone(),
            group: Some(
                device.room.as_ref().map_or(language.say("Sans pièce", "No room"), |room| &room.name).to_owned(),
            ),
        });
        page.controls.push(Control::Menu(Choice {
            label: language.say("Ajouter une courbe", "Add a curve").into(),
            setting: "add".into(),
            value: None,
            options: options.collect(),
            also: Vec::new(),
        }));
    }
    // Les courbes montrées restent les mêmes quand les valeurs changent.
    page.settings = vec![set(measure.key, &ids.join(BETWEEN)), set("add", "")];
    page
}

/// La durée, puis celle d'un point : environ 300 points par courbe.
fn period(text: &str) -> (&'static str, i64, u32) {
    match text {
        "week" => ("week", 7 * DAY_S, 1800),
        "month" => ("month", 30 * DAY_S, 7200),
        _ => ("day", DAY_S, 300),
    }
}

fn drawn(history::Point { at_s, low, mean, high }: history::Point) -> Point {
    Point { at_s, low, mean, high }
}

fn titled(device: &Device) -> String {
    match &device.room {
        Some(room) => format!("{}, {}", room.name, device.name),
        None => device.name.clone(),
    }
}

/// Les appareils qui donnent cette mesure. Un radiateur mesure sa propre
/// chaleur : il passe après un vrai capteur.
fn measuring<'a>(devices: &'a [Device], measure: &Measure) -> Vec<&'a Device> {
    let mut found: Vec<_> = devices.iter().filter(|device| device.capabilities.contains(&measure.capability)).collect();
    found.sort_by_key(|device| !device.capabilities.contains(&Capability::Humidity));
    found
}

/// La puissance actuelle, pour montrer d'abord les plus gros consommateurs.
fn power(device: &Device) -> u16 {
    let states = home::states(&device.id);
    states
        .into_iter()
        .find_map(|state| if let State::Consumption(watts) = state { Some(watts) } else { None })
        .unwrap_or(0)
}

/// Les appareils choisis, ou les premiers, avec celui qui vient d'être ajouté.
fn shown<'a>(all: &[&'a Device], kept: &str, added: &str, power: impl Fn(&Device) -> u16) -> Vec<&'a str> {
    let known = |id: &str| all.iter().find(|device| device.id == id).map(|device| device.id.as_str());
    let mut ids: Vec<_> = kept.split(BETWEEN).filter_map(known).collect();
    if ids.is_empty() {
        let mut first = all.to_vec();
        if first.iter().any(|device| device.capabilities.contains(&Capability::Consumption)) {
            first.sort_by_cached_key(|device| std::cmp::Reverse(power(device)));
        }
        ids = first.into_iter().take(FIRST).map(|device| device.id.as_str()).collect();
    }
    ids.extend(known(added).filter(|id| !ids.contains(id)));
    ids.truncate(MOST);
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, capabilities: &[Capability]) -> Device {
        Device { id: id.into(), name: id.into(), room: None, capabilities: capabilities.into() }
    }

    #[test]
    fn a_real_sensor_comes_before_a_heater() {
        let devices = [
            device("radiateur", &[Capability::Temperature]),
            device("a", &[Capability::Temperature, Capability::Humidity]),
        ];
        let ids: Vec<_> = measuring(&devices, &MEASURES[0]).into_iter().map(|device| &device.id).collect();
        assert_eq!(ids, ["a", "radiateur"]);
        assert!(measuring(&devices, &MEASURES[2]).is_empty());
    }

    #[test]
    fn the_first_curves_are_the_largest_consumers() {
        let devices = ["a", "b", "c", "d", "e", "f", "g"].map(|id| device(id, &[Capability::Consumption]));
        let all: Vec<_> = devices.iter().collect();
        let watts = |device: &Device| u16::from(device.id.as_bytes()[0]);
        assert_eq!(shown(&all, "", "", watts), ["g", "f", "e", "d"]);
        assert_eq!(shown(&all, "", "a", watts), ["g", "f", "e", "d", "a"]);
        assert_eq!(shown(&all, "b\na\nretiré", "a", watts), ["b", "a"]);
        assert_eq!(shown(&all, "a\nb\nc\nd\ne\nf", "g", watts).len(), MOST);
    }
}
