//! L'heure locale, que WebAssembly ne connaît pas.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

use crate::runtime::bindings::rusty_home::extension::clock::Moment;

fn known(zone: &str) -> Option<TimeZone> {
    TimeZone::get(zone).ok()
}

pub(crate) fn local(at_s: i64, zone: &str) -> Option<Moment> {
    let at = Timestamp::from_second(at_s).ok()?.to_zoned_datetime(known(zone)?);
    Some(Moment {
        year: at.year(),
        month: at.month().unsigned_abs(),
        day: at.day().unsigned_abs(),
        weekday: at.weekday().to_monday_one_offset().unsigned_abs(),
        hour: at.hour().unsigned_abs(),
        minute: at.minute().unsigned_abs(),
    })
}

/// Le début d'un jour, où un mois ou un jour hors des bornes déborde.
pub(crate) fn day_start(year: i16, month: i32, day: i32, zone: &str) -> Option<i64> {
    let from = |first: i32| i64::from(first) - 1;
    let months = Span::new().try_months(from(month)).ok()?;
    let days = Span::new().try_days(from(day)).ok()?;
    let first = Date::new(year, 1, 1).ok()?;
    let wanted = first.checked_add(months).ok()?.checked_add(days).ok()?;
    Some(wanted.to_zoned_datetime(known(zone)?).ok()?.timestamp().as_second())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TORONTO: &str = "America/Toronto";

    #[test]
    fn days_overflow_and_follow_the_clock_changes() {
        let start = |year, month, day| day_start(year, month, day, TORONTO).unwrap();
        assert_eq!(start(2026, 13, 1), start(2027, 1, 1));
        assert_eq!(start(2026, 3, 0), start(2026, 2, 28));
        // Le 8 mars 2026 n'a que 23 heures à Toronto.
        assert_eq!(start(2026, 3, 9) - start(2026, 3, 8), 23 * 3600);
        assert_eq!(day_start(2026, 1, 1, "Mars/Olympus"), None);
        assert_eq!(day_start(9999, i32::MAX, 1, TORONTO), None);

        let moment = local(start(2026, 12, 28) + 5 * 3600 + 120, TORONTO).unwrap();
        assert_eq!((moment.year, moment.month, moment.day, moment.weekday), (2026, 12, 28, 1));
        assert_eq!((moment.hour, moment.minute), (5, 2));
    }
}
