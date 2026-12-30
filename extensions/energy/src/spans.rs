//! Les durées de l'écran, à l'heure de la personne, et leurs noms.

use rusty_home_kit::clock::Moment;
use rusty_home_kit::screens::Language;

pub(crate) const HOUR_S: i64 = 3600;
const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];

const ENGLISH_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const ENGLISH_DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// L'horloge de la personne. Un essai la remplace.
pub(crate) trait Clock {
    fn local(&self, at_s: i64) -> Option<Moment>;
    fn day_start(&self, year: i16, month: i32, day: i32) -> Option<i64>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Span {
    Day,
    Week,
    Month,
    Year,
}

impl Span {
    pub(crate) fn read(text: &str) -> Self {
        match text {
            "week" => Self::Week,
            "month" => Self::Month,
            "year" => Self::Year,
            _ => Self::Day,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// Une durée et ses barres : une par heure, par jour ou par mois.
pub(crate) struct Stretch {
    /// Le début de chaque barre, puis la fin de la dernière.
    pub(crate) edges: Vec<i64>,
    pub(crate) name: String,
}

pub(crate) struct Calendar<C> {
    clock: C,
    now_s: i64,
    today: Moment,
    language: Language,
}

impl<C: Clock> Calendar<C> {
    pub(crate) fn new(clock: C, now_s: i64, language: Language) -> Option<Self> {
        let today = clock.local(now_s)?;
        Some(Self { clock, now_s, today, language })
    }

    /// Le début d'une barre de la durée, `back` durées avant celle de maintenant.
    /// Un numéro hors de la durée déborde sur ses voisines.
    fn edge(&self, span: Span, back: i32, index: i32) -> Option<i64> {
        let (month, day) = (i32::from(self.today.month), i32::from(self.today.day));
        let start = |month, day| self.clock.day_start(self.today.year, month, day);
        match span {
            // Un jour de changement d'heure a 23 ou 25 heures.
            Span::Day => Some(start(month, day - back)? + i64::from(index) * HOUR_S),
            // Une semaine commence le lundi.
            Span::Week => start(month, day + 1 - i32::from(self.today.weekday) - 7 * back + index),
            Span::Month => start(month - back, 1 + index),
            Span::Year => start(1 - 12 * back + index, 1),
        }
    }

    pub(crate) fn stretch(&self, span: Span, back: i32) -> Option<Stretch> {
        let end = self.edge(span, back - 1, 0)?;
        let edges = (0..).map_while(|index| self.edge(span, back, index).filter(|&edge| edge < end));
        // Un mois a 31 jours, et un jour 25 heures.
        let mut edges: Vec<_> = edges.take(40).collect();
        edges.push(end);
        Some(Stretch { name: self.name(span, back, *edges.first()?, end)?, edges })
    }

    fn name(&self, span: Span, back: i32, start_s: i64, end_s: i64) -> Option<String> {
        let start = self.clock.local(start_s)?;
        Some(match (span, back) {
            (Span::Day, 0) => self.language.say("Aujourd’hui", "Today").into(),
            (Span::Day, 1) => self.language.say("Hier", "Yesterday").into(),
            (Span::Day, _) => self.named_day(&start),
            (Span::Week, 0) => self.language.say("Cette semaine", "This week").into(),
            (Span::Week, 1) => self.language.say("La semaine dernière", "Last week").into(),
            (Span::Week, _) => {
                let last = self.clock.local(end_s - 1)?;
                let (from, to) = (self.month(&start), self.month(&last));
                match (self.language, start.month == last.month) {
                    (Language::French, true) => format!("Du {} au {} {to}", ordinal(start.day), last.day),
                    (Language::French, false) => {
                        format!("Du {} {from} au {} {to}", ordinal(start.day), ordinal(last.day))
                    }
                    (Language::English, true) => format!("{from} {} to {}", start.day, last.day),
                    (Language::English, false) => format!("{from} {} to {to} {}", start.day, last.day),
                }
            }
            (Span::Month, _) => format!("{} {}", capital(self.month(&start)), start.year),
            (Span::Year, _) => start.year.to_string(),
        })
    }

    fn month(&self, moment: &Moment) -> &'static str {
        self.language.say(MONTHS, ENGLISH_MONTHS)[usize::from(moment.month) - 1]
    }

    fn weekday(&self, moment: &Moment) -> &'static str {
        self.language.say(DAYS, ENGLISH_DAYS)[usize::from(moment.weekday) - 1]
    }

    /// Un jour avec sa date, par exemple « Lundi 28 décembre ».
    fn named_day(&self, moment: &Moment) -> String {
        let (day, month) = (self.weekday(moment), self.month(moment));
        match self.language {
            Language::French => capital(&format!("{day} {} {month}", ordinal(moment.day))),
            Language::English => format!("{day}, {month} {}", moment.day),
        }
    }

    /// Une barre en quelques mots, et le repère écrit dessous s'il y a la place.
    pub(crate) fn bar(&self, span: Span, start_s: i64, end_s: i64) -> Option<(String, Option<String>)> {
        let start = self.clock.local(start_s)?;
        Some(match span {
            Span::Day => {
                let end = self.clock.local(end_s)?;
                let hour = |hour: u8| self.language.say(format!("{hour} h"), format!("{hour}:00"));
                let (from, to) = (hour(start.hour), hour(end.hour));
                let name = self.language.say(format!("De {from} à {to}"), format!("{from} to {to}"));
                (name, start.hour.is_multiple_of(6).then_some(from))
            }
            Span::Week => {
                let short = self.weekday(&start).chars().take(3).collect::<String>();
                (self.named_day(&start), Some(self.language.say(format!("{short}."), short)))
            }
            Span::Month => {
                let mark = (start.day % 5 == 1 && start.day < 31).then(|| start.day.to_string());
                (self.named_day(&start), mark)
            }
            Span::Year => {
                let name = capital(self.month(&start));
                let letter = name.chars().next().map(String::from);
                (name, letter)
            }
        })
    }

    /// La durée d'avant, arrêtée au même avancement si celle-ci n'est pas finie.
    /// Sa première heure ou son premier jour est à part, pour savoir si elle a
    /// été mesurée dès le début.
    pub(crate) fn before(&self, span: Span, back: i32) -> Option<Vec<i64>> {
        let start = self.edge(span, back, 0)?;
        let previous = self.edge(span, back + 1, 0)?;
        let end = if back == 0 {
            // L'énergie est rangée par heure : l'heure en cours compte en entier.
            let hours = (self.now_s - start + HOUR_S - 1) / HOUR_S;
            (previous + hours.max(1) * HOUR_S).min(start)
        } else {
            start
        };
        let first = previous + if span == Span::Day { HOUR_S } else { 24 * HOUR_S };
        Some(if first < end { vec![previous, first, end] } else { vec![previous, end] })
    }
}

fn ordinal(day: u8) -> String {
    if day == 1 { "1er".into() } else { day.to_string() }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Une horloge en temps universel, assez pour l'année 2026 et ses voisines.
    struct Utc;

    const DAY_S: i64 = 24 * HOUR_S;

    fn leap(year: i64) -> bool {
        year % 4 == 0
    }

    fn length(year: i64, month: i64) -> i64 {
        [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month as usize - 1]
    }

    impl Clock for Utc {
        fn local(&self, at_s: i64) -> Option<Moment> {
            let mut days = at_s.div_euclid(DAY_S);
            let weekday = (days + 3).rem_euclid(7) + 1;
            let (mut year, mut month) = (1970, 1);
            while days >= length(year, month) {
                days -= length(year, month);
                (year, month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            }
            let clock = at_s.rem_euclid(DAY_S);
            Some(Moment {
                year: year as i16,
                month: month as u8,
                day: days as u8 + 1,
                weekday: weekday as u8,
                hour: (clock / HOUR_S) as u8,
                minute: (clock % HOUR_S / 60) as u8,
            })
        }

        fn day_start(&self, year: i16, month: i32, day: i32) -> Option<i64> {
            let months = i64::from(year) * 12 + i64::from(month) - 1;
            let before = (1970 * 12..months).map(|month| length(month / 12, month % 12 + 1)).sum::<i64>();
            Some((before + i64::from(day) - 1) * DAY_S)
        }
    }

    fn calendar() -> Calendar<Utc> {
        in_language(Language::French)
    }

    fn in_language(language: Language) -> Calendar<Utc> {
        // Mercredi 30 décembre 2026, 15 h 20.
        let now = Utc.day_start(2026, 12, 30).unwrap() + 15 * HOUR_S + 20 * 60;
        Calendar::new(Utc, now, language).unwrap()
    }

    fn stretch(span: Span, back: i32) -> (String, usize) {
        let Stretch { edges, name } = calendar().stretch(span, back).unwrap();
        assert!(edges.is_sorted_by(|a, b| a < b));
        (name, edges.len() - 1)
    }

    #[test]
    fn spans_are_named_and_cut() {
        assert_eq!(stretch(Span::Day, 0), ("Aujourd’hui".into(), 24));
        assert_eq!(stretch(Span::Day, 2), ("Lundi 28 décembre".into(), 24));
        assert_eq!(stretch(Span::Week, 0), ("Cette semaine".into(), 7));
        assert_eq!(stretch(Span::Week, 2), ("Du 14 au 20 décembre".into(), 7));
        assert_eq!(stretch(Span::Week, 4), ("Du 30 novembre au 6 décembre".into(), 7));
        assert_eq!(stretch(Span::Month, 1), ("Novembre 2026".into(), 30));
        assert_eq!(stretch(Span::Month, 10), ("Février 2026".into(), 28));
        assert_eq!(stretch(Span::Year, 1), ("2025".into(), 12));
    }

    #[test]
    fn bars_are_named() {
        let calendar = calendar();
        let bar = |span, back, index: usize| {
            let edges = calendar.stretch(span, back).unwrap().edges;
            calendar.bar(span, edges[index], edges[index + 1]).unwrap()
        };
        assert_eq!(bar(Span::Day, 0, 6), ("De 6 h à 7 h".into(), Some("6 h".into())));
        assert_eq!(bar(Span::Day, 0, 23), ("De 23 h à 0 h".into(), None));
        assert_eq!(bar(Span::Week, 0, 0), ("Lundi 28 décembre".into(), Some("lun.".into())));
        assert_eq!(bar(Span::Month, 0, 0), ("Mardi 1er décembre".into(), Some("1".into())));
        assert_eq!(bar(Span::Year, 0, 11), ("Décembre".into(), Some("D".into())));
    }

    #[test]
    fn spans_read_in_english() {
        let calendar = in_language(Language::English);
        let name = |span, back| calendar.stretch(span, back).unwrap().name;
        assert_eq!(name(Span::Day, 0), "Today");
        assert_eq!(name(Span::Day, 2), "Monday, December 28");
        assert_eq!(name(Span::Week, 2), "December 14 to 20");
        assert_eq!(name(Span::Week, 4), "November 30 to December 6");
        assert_eq!(name(Span::Month, 1), "November 2026");
        let bar = |span, index: usize| {
            let edges = calendar.stretch(span, 0).unwrap().edges;
            calendar.bar(span, edges[index], edges[index + 1]).unwrap()
        };
        assert_eq!(bar(Span::Day, 18), ("18:00 to 19:00".into(), Some("18:00".into())));
        assert_eq!(bar(Span::Week, 0), ("Monday, December 28".into(), Some("Mon".into())));
    }

    #[test]
    fn an_unfinished_span_is_compared_with_the_same_part_of_the_last_one() {
        let calendar = calendar();
        let today = Utc.day_start(2026, 12, 30).unwrap();
        let yesterday = today - DAY_S;
        assert_eq!(calendar.before(Span::Day, 0), Some(vec![yesterday, yesterday + HOUR_S, yesterday + 16 * HOUR_S]));
        assert_eq!(calendar.before(Span::Day, 1), Some(vec![yesterday - DAY_S, yesterday - 23 * HOUR_S, yesterday]));
        // Novembre est plus court : il compte en entier au 31 décembre.
        let month = calendar.before(Span::Month, 0).unwrap();
        assert_eq!(month[2] - month[0], 29 * DAY_S + 16 * HOUR_S);
    }
}
