//! Les durées de l'écran, à l'heure de la personne, et leurs noms.

use rusty_home_kit::clock::Moment;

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
}

impl<C: Clock> Calendar<C> {
    pub(crate) fn new(clock: C, now_s: i64) -> Option<Self> {
        let today = clock.local(now_s)?;
        Some(Self { clock, now_s, today })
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
            (Span::Day, 0) => "Aujourd’hui".into(),
            (Span::Day, 1) => "Hier".into(),
            (Span::Day, _) => capital(&named_day(&start)),
            (Span::Week, 0) => "Cette semaine".into(),
            (Span::Week, 1) => "La semaine dernière".into(),
            (Span::Week, _) => {
                let last = self.clock.local(end_s - 1)?;
                let month = |moment: &Moment| MONTHS[usize::from(moment.month) - 1];
                if start.month == last.month {
                    format!("Du {} au {} {}", ordinal(start.day), last.day, month(&last))
                } else {
                    format!("Du {} {} au {} {}", ordinal(start.day), month(&start), ordinal(last.day), month(&last))
                }
            }
            (Span::Month, _) => format!("{} {}", capital(MONTHS[usize::from(start.month) - 1]), start.year),
            (Span::Year, _) => start.year.to_string(),
        })
    }

    /// Une barre en quelques mots, et le repère écrit dessous s'il y a la place.
    pub(crate) fn bar(&self, span: Span, start_s: i64, end_s: i64) -> Option<(String, Option<String>)> {
        let start = self.clock.local(start_s)?;
        Some(match span {
            Span::Day => {
                let end = self.clock.local(end_s)?;
                let mark = start.hour.is_multiple_of(6).then(|| format!("{} h", start.hour));
                (format!("De {} h à {} h", start.hour, end.hour), mark)
            }
            Span::Week => {
                let short = DAYS[usize::from(start.weekday) - 1].chars().take(3).collect::<String>();
                (capital(&named_day(&start)), Some(format!("{short}.")))
            }
            Span::Month => {
                let mark = (start.day % 5 == 1 && start.day < 31).then(|| start.day.to_string());
                (capital(&named_day(&start)), mark)
            }
            Span::Year => {
                let name = capital(MONTHS[usize::from(start.month) - 1]);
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

fn named_day(moment: &Moment) -> String {
    let (day, month) = (DAYS[usize::from(moment.weekday) - 1], MONTHS[usize::from(moment.month) - 1]);
    format!("{day} {} {month}", ordinal(moment.day))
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
        // Mercredi 30 décembre 2026, 15 h 20.
        let now = Utc.day_start(2026, 12, 30).unwrap() + 15 * HOUR_S + 20 * 60;
        Calendar::new(Utc, now).unwrap()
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
