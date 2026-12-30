//! L'écran Énergie. Cette extension est livrée avec Rusty Home.
//!
//! Rusty Home garde l'énergie de chaque appareil, heure par heure. L'extension
//! choisit les durées, compare et classe, puis décrit l'écran.

use std::collections::BTreeMap;

use rusty_home_kit::history::{self, Used};
use rusty_home_kit::screens::{
    self, Arrangement, Bar, Bars, Choice, Content, Control, Figure, Language, LiveTotal, Page, Ranking, Section, Share,
    Steps, Unit, chosen, one, set,
};
use rusty_home_kit::{Capability, Device, Event, Extension, Visit, clock, extension, home, log};

mod spans;

use spans::{Calendar, Clock, Span, Stretch};

/// Le passé est gardé deux ans.
const FURTHEST: i32 = 800;

struct Energy;

extension!(Energy, "manifest.json");

impl Extension for Energy {
    fn start() -> Result<Self, String> {
        Ok(Self)
    }

    fn handle(&mut self, event: Event) {
        let Event::Visited(visit) = event else { return };
        let page = page(&visit).unwrap_or_else(|| unread(Language::of(&visit)));
        if let Err(refusal) = screens::answer(visit.id, &page) {
            log::warning(&format!("écran refusé : {refusal:?}"));
        }
    }
}

/// L'heure de la personne qui regarde.
struct Local(String);

impl Clock for Local {
    fn local(&self, at_s: i64) -> Option<clock::Moment> {
        clock::local(at_s, &self.0)
    }

    fn day_start(&self, year: i16, month: i32, day: i32) -> Option<i64> {
        clock::day_start(year, month, day, &self.0)
    }
}

/// L'écran quand l'énergie n'a pas pu être lue.
fn unread(language: Language) -> Page {
    let text = language.say(
        "L’énergie n’a pas pu être lue. Réessaie dans un instant.",
        "Energy could not be read. Try again in a moment.",
    );
    let section = Section {
        title: None,
        label: language.say("Énergie", "Energy").into(),
        controls: Vec::new(),
        contents: vec![Content::Text(text.into())],
    };
    Page {
        text: None,
        now: None,
        controls: Vec::new(),
        arrangement: Arrangement::Grid,
        sections: vec![section],
        note: None,
        settings: Vec::new(),
    }
}

fn page(visit: &Visit) -> Option<Page> {
    let language = Language::of(visit);
    let span = Span::read(chosen(visit, "span"));
    let back = chosen(visit, "back").parse().unwrap_or(0).clamp(0, FURTHEST);
    let by_room = chosen(visit, "by") == "room";
    let calendar = Calendar::new(Local(visit.zone.clone()), visit.now_s, language)?;
    let Stretch { edges, name } = calendar.stretch(span, back)?;
    let used = history::energy(&edges).ok()?;
    let all = total(&used);
    let compared = history::energy(&calendar.before(span, back)?)
        .ok()
        .and_then(|then| comparison(language, span, back, all, &then));

    let bars = edges.windows(2).enumerate().map(|(index, edge)| {
        let (name, mark) = calendar.bar(span, edge[0], edge[1])?;
        Some(Bar { name, mark, value: used.iter().filter_map(|used| used.joules.get(index)).sum() })
    });
    let bars = Bars {
        label: format!("{}, {name}", language.say("énergie", "energy")),
        unit: Unit::Energy,
        bars: bars.collect::<Option<_>>()?,
    };
    let shares = shares(language, &used, &home::devices(), by_room);
    let ranking = if shares.is_empty() {
        let text = language.say(
            "Aucune énergie mesurée. Une prise ou un appareil qui donne sa puissance apparaît ici après cinq minutes.",
            "No energy measured. A plug or a device that reports its power appears here after five minutes.",
        );
        Content::Text(text.into())
    } else {
        Content::Ranking(Ranking { unit: Unit::Energy, shares })
    };
    let consumers = language.say("Ce qui consomme", "What uses energy");
    let step = |back: i32| vec![set("back", &back.to_string())];
    let figure = Figure { value: energy(language, all), detail: compared.unwrap_or_default() };
    Some(Page {
        text: None,
        now: Some(LiveTotal {
            label: language.say("En ce moment", "Right now").into(),
            capability: Capability::Consumption,
        }),
        controls: vec![
            Control::Segments(Choice {
                label: language.say("Durée", "Period").into(),
                setting: "span".into(),
                value: Some(span.as_str().into()),
                options: vec![
                    one("day", language.say("Jour", "Day")),
                    one("week", language.say("Semaine", "Week")),
                    one("month", language.say("Mois", "Month")),
                    one("year", language.say("Année", "Year")),
                ],
                also: vec![set("back", "")],
            }),
            Control::Steps(Steps {
                title: name,
                previous_label: language.say("Durée précédente", "Previous period").into(),
                previous: (back < FURTHEST).then(|| step(back + 1)),
                next_label: language.say("Durée suivante", "Next period").into(),
                next: (back > 0).then(|| step(back - 1)),
            }),
        ],
        arrangement: Arrangement::Aside,
        sections: vec![
            Section {
                title: None,
                label: "Total".into(),
                controls: Vec::new(),
                contents: vec![Content::Figure(figure), Content::Bars(bars)],
            },
            Section {
                title: Some(consumers.into()),
                label: consumers.into(),
                controls: vec![Control::Segments(Choice {
                    label: language.say("Regrouper", "Group by").into(),
                    setting: "by".into(),
                    value: Some(if by_room { "room" } else { "device" }.into()),
                    options: vec![
                        one("device", language.say("Appareils", "Devices")),
                        one("room", language.say("Pièces", "Rooms")),
                    ],
                    also: Vec::new(),
                })],
                contents: vec![ranking],
            },
        ],
        note: None,
        settings: Vec::new(),
    })
}

fn total(used: &[Used]) -> i64 {
    used.iter().flat_map(|used| &used.joules).sum()
}

/// Un nombre avec une séparation entre les milliers : une espace fine, ou une virgule en anglais.
fn whole(language: Language, value: i64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(language.say('\u{202f}', ','));
        }
        out.push(digit);
    }
    out
}

/// Une énergie avec trois chiffres au plus d'utiles, par exemple « 8,2 kWh ».
fn energy(language: Language, joules: i64) -> String {
    let rounded = |unit: i64| (joules + unit / 2) / unit;
    if rounded(3600) < 1000 {
        return format!("{}\u{a0}Wh", rounded(3600));
    }
    let tenths = rounded(360_000);
    if tenths >= 1000 {
        return format!("{}\u{a0}kWh", whole(language, rounded(3_600_000)));
    }
    match (tenths / 10, tenths % 10) {
        (kilo, 0) => format!("{kilo}\u{a0}kWh"),
        (kilo, tenth) => format!("{kilo}{}{tenth}\u{a0}kWh", language.say(',', '.')),
    }
}

/// L'écart avec la durée d'avant, ou rien si elle n'a pas été mesurée dès le début.
fn comparison(language: Language, span: Span, back: i32, now: i64, then: &[Used]) -> Option<String> {
    let measured: i64 = then.iter().filter_map(|used| used.joules.first()).sum();
    if measured <= 0 {
        return None;
    }
    let then = total(then);
    let change = ((now - then) * 200 + then).div_euclid(2 * then);
    let than = match (span, back) {
        (Span::Day, 0) => language.say("qu’hier à la même heure", "yesterday at the same time"),
        (Span::Day, _) => language.say("que la veille", "the day before"),
        (Span::Week, 0) => language.say("que la semaine dernière au même moment", "the same point last week"),
        (Span::Week, _) => language.say("que la semaine d’avant", "the week before"),
        (Span::Month, 0) => language.say("que le mois dernier au même moment", "the same point last month"),
        (Span::Month, _) => language.say("que le mois d’avant", "the month before"),
        (Span::Year, 0) => language.say("que l’an dernier au même moment", "the same point last year"),
        (Span::Year, _) => language.say("que l’année d’avant", "the year before"),
    };
    let amount = whole(language, change.abs());
    Some(match (language, change) {
        (Language::French, 0) => format!("Autant {than}"),
        (Language::French, 1..) => format!("{amount}\u{a0}% de plus {than}"),
        (Language::French, _) => format!("{amount}\u{a0}% de moins {than}"),
        (Language::English, 0) => format!("Same as {than}"),
        (Language::English, 1..) => format!("{amount}% more than {than}"),
        (Language::English, _) => format!("{amount}% less than {than}"),
    })
}

/// Ce qui consomme, du plus gourmand au plus sobre.
fn shares(language: Language, used: &[Used], devices: &[Device], by_room: bool) -> Vec<Share> {
    let devices: BTreeMap<_, _> = devices.iter().map(|device| (&device.id, device)).collect();
    let mut shares: BTreeMap<&str, Share> = BTreeMap::new();
    for used in used {
        let device = devices.get(&used.device);
        let room = device.and_then(|device| device.room.as_ref());
        let (key, name, detail) = if by_room {
            let (key, name) = room
                .map_or(("", language.say("Sans pièce", "No room")), |room| (room.id.as_str(), room.name.as_str()));
            (key, name, None)
        } else {
            // Un appareil retiré garde son énergie passée.
            let name = device.map_or(language.say("Appareil retiré", "Removed device"), |device| &device.name);
            (used.device.as_str(), name, room.map(|room| room.name.clone()))
        };
        let share = shares.entry(key).or_insert_with(|| Share { name: name.to_owned(), detail, value: 0 });
        share.value += used.joules.iter().sum::<i64>();
    }
    let mut shares: Vec<_> = shares.into_values().filter(|share| share.value > 0).collect();
    shares.sort_by_key(|share| -share.value);
    shares
}

#[cfg(test)]
mod tests {
    use rusty_home_kit::Room;

    use super::*;

    fn used(device: &str, joules: &[i64]) -> Used {
        Used { device: device.into(), joules: joules.into() }
    }

    #[test]
    fn energy_reads_easily() {
        for (joules, text) in [
            (0, "0 Wh"),
            (999 * 3600, "999 Wh"),
            (1000 * 3600, "1 kWh"),
            (8_230 * 3600, "8,2 kWh"),
            (99_960 * 3600, "100 kWh"),
            (1_234_567 * 3600, "1\u{202f}235 kWh"),
        ] {
            assert_eq!(energy(Language::French, joules).replace('\u{a0}', " "), text);
        }
    }

    #[test]
    fn a_page_reads_in_english() {
        let plain = |joules| energy(Language::English, joules).replace('\u{a0}', " ");
        assert_eq!((plain(8_230 * 3600), plain(1_234_567 * 3600)), ("8.2 kWh".into(), "1,235 kWh".into()));
        let than = |span, back, now| comparison(Language::English, span, back, now, &[used("four", &[50, 50])]);
        assert_eq!(than(Span::Day, 0, 150).as_deref(), Some("50% more than yesterday at the same time"));
        assert_eq!(than(Span::Week, 1, 80).as_deref(), Some("20% less than the week before"));
        assert_eq!(than(Span::Month, 0, 100).as_deref(), Some("Same as the same point last month"));
        let kept = shares(Language::English, &[used("x", &[1])], &[], false);
        assert_eq!(kept[0].name, "Removed device");
    }

    #[test]
    fn a_comparison_needs_a_full_past() {
        let than = |now, then: &[i64]| {
            comparison(Language::French, Span::Day, 0, now, &[used("four", then)])
                .map(|text| text.replace('\u{a0}', " "))
        };
        assert_eq!(than(150, &[50, 50]).as_deref(), Some("50 % de plus qu’hier à la même heure"));
        assert_eq!(than(80, &[50, 50]).as_deref(), Some("20 % de moins qu’hier à la même heure"));
        assert_eq!(than(100, &[50, 50]).as_deref(), Some("Autant qu’hier à la même heure"));
        assert_eq!(than(100, &[0, 100]), None);
        assert_eq!(comparison(Language::French, Span::Year, 1, 1, &[]), None);
    }

    #[test]
    fn shares_are_ranked() {
        let device = |id: &str, room: Option<&str>| Device {
            id: id.into(),
            name: id.to_uppercase(),
            room: room.map(|room| Room { id: room.into(), name: "Chambre".into() }),
            capabilities: vec![Capability::Consumption],
        };
        let devices = [device("a", Some("1")), device("b", Some("2")), device("c", Some("1")), device("d", None)];
        let used = [used("a", &[1, 1]), used("b", &[5, 0]), used("c", &[4, 0]), used("d", &[0, 0]), used("x", &[1, 0])];
        let ranked = |by_room| -> Vec<_> {
            shares(Language::French, &used, &devices, by_room)
                .into_iter()
                .map(|share| (share.name, share.value))
                .collect()
        };
        let named = |all: &[(&str, i64)]| all.iter().map(|&(name, value)| (name.to_owned(), value)).collect::<Vec<_>>();
        assert_eq!(ranked(false), named(&[("B", 5), ("C", 4), ("A", 2), ("Appareil retiré", 1)]));
        // Deux pièces de même nom restent séparées.
        assert_eq!(ranked(true), named(&[("Chambre", 6), ("Chambre", 5), ("Sans pièce", 1)]));
    }
}
