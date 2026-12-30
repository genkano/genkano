//! L'heure locale et le soleil.

use std::collections::BTreeSet;
use std::fmt;

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sunrise::{Coordinates, SolarDay, SolarEvent};

use crate::definition::Invalid;

/// Jours parcourus pour trouver le prochain lever ou coucher. Près des pôles,
/// il peut manquer pendant des mois.
const SEARCH_DAYS: i32 = 370;
/// Le décalage le plus long avec le soleil, en minutes.
const MAX_OFFSET: i16 = 6 * 60;

/// Un jour de la semaine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl From<Weekday> for Day {
    fn from(day: Weekday) -> Self {
        match day {
            Weekday::Monday => Self::Monday,
            Weekday::Tuesday => Self::Tuesday,
            Weekday::Wednesday => Self::Wednesday,
            Weekday::Thursday => Self::Thursday,
            Weekday::Friday => Self::Friday,
            Weekday::Saturday => Self::Saturday,
            Weekday::Sunday => Self::Sunday,
        }
    }
}

/// Les jours concernés. Tous, si la liste est vide.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Days(BTreeSet<Day>);

impl Days {
    pub(crate) fn every(&self) -> bool {
        self.0.is_empty()
    }

    fn contains(&self, date: Date) -> bool {
        self.every() || self.0.contains(&date.weekday().into())
    }
}

/// Une heure de la journée, écrite « 07:30 ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeOfDay {
    hour: i8,
    minute: i8,
}

impl TryFrom<String> for TimeOfDay {
    type Error = Invalid;

    fn try_from(text: String) -> Result<Self, Invalid> {
        let number = |text: &str, max| {
            let digits = text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_digit());
            text.parse().ok().filter(|value| digits && *value <= max).ok_or(Invalid::Time)
        };
        let (hour, minute) = text.split_once(':').ok_or(Invalid::Time)?;
        Ok(Self { hour: number(hour, 23)?, minute: number(minute, 59)? })
    }
}

impl From<TimeOfDay> for String {
    fn from(time: TimeOfDay) -> Self {
        time.to_string()
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

/// Un décalage en minutes, de 6 heures avant à 6 heures après.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i16", into = "i16")]
pub struct Offset(i16);

impl TryFrom<i16> for Offset {
    type Error = Invalid;

    fn try_from(minutes: i16) -> Result<Self, Invalid> {
        if (-MAX_OFFSET..=MAX_OFFSET).contains(&minutes) { Ok(Self(minutes)) } else { Err(Invalid::Offset) }
    }
}

impl From<Offset> for i16 {
    fn from(offset: Offset) -> Self {
        offset.0
    }
}

/// Un moment du soleil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sun {
    /// Le lever.
    Sunrise,
    /// Le coucher.
    Sunset,
}

/// L'endroit de la maison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawPlace")]
pub struct Place {
    latitude: f64,
    longitude: f64,
    time_zone: String,
}

#[derive(Deserialize)]
struct RawPlace {
    latitude: f64,
    longitude: f64,
    time_zone: String,
}

impl TryFrom<RawPlace> for Place {
    type Error = Invalid;

    fn try_from(RawPlace { latitude, longitude, time_zone }: RawPlace) -> Result<Self, Invalid> {
        Coordinates::new(latitude, longitude).ok_or(Invalid::Coordinates)?;
        TimeZone::get(&time_zone).map_err(|_| Invalid::TimeZone)?;
        Ok(Self { latitude, longitude, time_zone })
    }
}

impl Place {
    /// La latitude et la longitude, en degrés.
    pub fn coordinates(&self) -> (f64, f64) {
        (self.latitude, self.longitude)
    }
}

/// L'heure locale et le soleil d'un endroit.
#[derive(Debug, Clone)]
pub struct Calendar {
    zone: TimeZone,
    coordinates: Option<Coordinates>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self { zone: TimeZone::UTC, coordinates: None }
    }
}

impl Calendar {
    /// L'heure de cette machine, sans savoir où est le soleil.
    pub fn system() -> Self {
        Self { zone: TimeZone::system(), coordinates: None }
    }

    /// L'heure d'un fuseau, comme `America/Toronto` ou `EST5EDT,M3.2.0,M11.1.0`,
    /// sans savoir où est le soleil. Un fuseau inconnu donne l'heure universelle.
    pub fn zone(name: &str) -> Self {
        let zone = TimeZone::get(name).or_else(|_| TimeZone::posix(name)).unwrap_or(TimeZone::UTC);
        Self { zone, coordinates: None }
    }

    fn local(&self, now: Timestamp) -> DateTime {
        self.zone.to_datetime(now)
    }

    fn sun(&self, sun: Sun, date: Date) -> Option<Timestamp> {
        let event = match sun {
            Sun::Sunrise => SolarEvent::Sunrise,
            Sun::Sunset => SolarEvent::Sunset,
        };
        let (year, month, day) = (date.year().into(), date.month().try_into().ok()?, date.day().try_into().ok()?);
        let date = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
        let time = SolarDay::new(self.coordinates?, date).event_time(event)?;
        Timestamp::from_second(time.timestamp()).ok()
    }

    /// La prochaine fois que l'horloge passe par cette heure. Au printemps, une
    /// heure sautée se rattrape une heure plus tard ; en automne, une heure
    /// répétée ne compte qu'une fois.
    pub(crate) fn next_time(&self, at: TimeOfDay, days: &Days, after: Timestamp) -> Option<Timestamp> {
        let today = self.local(after).date();
        (0..=8).find_map(|day| {
            let date = today.checked_add(day.days()).ok()?;
            let time = self.zone.to_ambiguous_timestamp(date.at(at.hour, at.minute, 0, 0)).compatible().ok()?;
            (time > after && days.contains(date)).then_some(time)
        })
    }

    pub(crate) fn next_sun(&self, sun: Sun, offset: Offset, days: &Days, after: Timestamp) -> Option<Timestamp> {
        self.coordinates?;
        let today = self.local(after).date();
        (-1..=SEARCH_DAYS).find_map(|day| {
            let date = today.checked_add(day.days()).ok()?;
            let time = self.sun(sun, date)?.checked_add(SignedDuration::from_mins(offset.0.into())).ok()?;
            (time > after && days.contains(date)).then_some(time)
        })
    }

    /// Le moment est entre ces deux heures. Une plage qui passe minuit compte
    /// pour le jour où elle commence.
    pub(crate) fn between(&self, after: TimeOfDay, before: TimeOfDay, days: &Days, now: Timestamp) -> bool {
        let local = self.local(now);
        let time = TimeOfDay { hour: local.hour(), minute: local.minute() };
        let started_yesterday = after > before && time < before;
        let inside = if after < before { after <= time && time < before } else { after <= time || time < before };
        let start = if started_yesterday { local.date().yesterday().ok() } else { Some(local.date()) };
        inside && start.is_some_and(|date| days.contains(date))
    }

    /// Le soleil est levé. `None` si l'endroit est inconnu, ou près des pôles
    /// un jour sans lever ni coucher.
    pub(crate) fn sun_is_up(&self, now: Timestamp) -> Option<bool> {
        let today = self.local(now).date();
        let mut known = false;
        for day in -1..=1 {
            let date = today.checked_add(day.days()).ok()?;
            let (Some(rise), Some(set)) = (self.sun(Sun::Sunrise, date), self.sun(Sun::Sunset, date)) else { continue };
            known = true;
            if rise <= now && now < set {
                return Some(true);
            }
        }
        known.then_some(false)
    }
}

impl From<&Place> for Calendar {
    fn from(place: &Place) -> Self {
        // Un endroit existant est déjà vérifié.
        let zone = TimeZone::get(&place.time_zone).unwrap_or(TimeZone::UTC);
        Self { zone, coordinates: Coordinates::new(place.latitude, place.longitude) }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(latitude: f64, longitude: f64, zone: &str) -> Calendar {
        let place: Place =
            serde_json::from_value(json!({"latitude": latitude, "longitude": longitude, "time_zone": zone})).unwrap();
        Calendar::from(&place)
    }

    fn paris() -> Calendar {
        at(48.8566, 2.3522, "Europe/Paris")
    }

    fn time(text: &str) -> TimeOfDay {
        TimeOfDay::try_from(text.to_owned()).unwrap()
    }

    fn days(value: serde_json::Value) -> Days {
        serde_json::from_value(value).unwrap()
    }

    fn moment(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn what_does_not_exist_is_refused() {
        for text in ["24:00", "7:30", "07:60", "+7:30", "0730", "07:3a", ""] {
            assert!(TimeOfDay::try_from(text.to_owned()).is_err(), "{text}");
        }
        assert_eq!(time("07:05").to_string(), "07:05");
        assert!(Offset::try_from(361).is_err());
        for (latitude, longitude, zone) in [(91.0, 0.0, "UTC"), (0.0, 181.0, "UTC"), (0.0, 0.0, "Mars/Base")] {
            let place = json!({"latitude": latitude, "longitude": longitude, "time_zone": zone});
            assert!(serde_json::from_value::<Place>(place).is_err());
        }
    }

    #[test]
    fn a_time_follows_the_local_clock() {
        let next = |at, wanted: &Days, after| paris().next_time(time(at), wanted, moment(after)).unwrap().to_string();
        let every = Days::default();
        assert_eq!(next("07:30", &every, "2026-01-05T06:29:59Z"), "2026-01-05T06:30:00Z");
        assert_eq!(next("07:30", &every, "2026-01-05T06:30:00Z"), "2026-01-06T06:30:00Z");
        // Le 5 janvier 2026 est un lundi.
        assert_eq!(next("07:30", &days(json!(["monday"])), "2026-01-05T07:00:00Z"), "2026-01-12T06:30:00Z");
        assert_eq!(next("07:30", &days(json!(["saturday", "sunday"])), "2026-01-05T07:00:00Z"), "2026-01-10T06:30:00Z");
    }

    #[test]
    fn clock_changes_neither_skip_nor_repeat() {
        let next = |after| paris().next_time(time("02:30"), &Days::default(), moment(after)).unwrap().to_string();
        // Le 29 mars 2026, 2 h 30 n'existe pas : ce sera 3 h 30 d'été.
        assert_eq!(next("2026-03-28T12:00:00Z"), "2026-03-29T01:30:00Z");
        assert_eq!(next("2026-03-29T01:30:00Z"), "2026-03-30T00:30:00Z");
        // Le 25 octobre 2026, 2 h 30 passe deux fois : seule la première compte.
        assert_eq!(next("2026-10-24T12:00:00Z"), "2026-10-25T00:30:00Z");
        assert_eq!(next("2026-10-25T00:30:00Z"), "2026-10-26T01:30:00Z");
    }

    #[test]
    fn the_sun_depends_on_the_place() {
        // Paris au solstice d'été : lever à 5 h 47 et coucher à 21 h 58, à deux minutes près.
        let close = |found: Option<Timestamp>, expected: &str| {
            let gap = found.unwrap().duration_since(moment(expected)).abs();
            assert!(gap < SignedDuration::from_mins(3), "{found:?} au lieu de {expected}");
        };
        let next = |sun, minutes, after| {
            paris().next_sun(sun, Offset::try_from(minutes).unwrap(), &Days::default(), moment(after))
        };
        close(next(Sun::Sunrise, 0, "2026-06-21T00:00:00Z"), "2026-06-21T03:47:00Z");
        close(next(Sun::Sunset, 0, "2026-06-21T00:00:00Z"), "2026-06-21T19:58:00Z");
        close(next(Sun::Sunset, -30, "2026-06-21T00:00:00Z"), "2026-06-21T19:28:00Z");
        close(next(Sun::Sunrise, 0, "2026-06-21T12:00:00Z"), "2026-06-22T03:47:00Z");
        assert_eq!(paris().sun_is_up(moment("2026-06-21T12:00:00Z")), Some(true));
        assert_eq!(paris().sun_is_up(moment("2026-06-21T23:00:00Z")), Some(false));
        assert_eq!(Calendar::default().sun_is_up(moment("2026-06-21T12:00:00Z")), None);
        // À Auckland, le jour local est déjà le lendemain à midi UTC.
        let auckland = at(-36.85, 174.76, "Pacific/Auckland");
        assert_eq!(auckland.sun_is_up(moment("2026-01-10T00:00:00Z")), Some(true));
        assert_eq!(auckland.sun_is_up(moment("2026-01-10T12:00:00Z")), Some(false));
    }

    #[test]
    fn a_day_without_sunset_is_unknown() {
        let tromso = at(69.65, 18.96, "Europe/Oslo");
        assert_eq!(tromso.sun_is_up(moment("2026-06-21T12:00:00Z")), None);
        let after = moment("2026-06-21T12:00:00Z");
        let next = tromso.next_sun(Sun::Sunset, Offset::default(), &Days::default(), after).unwrap();
        assert!(next > moment("2026-07-15T00:00:00Z") && next < moment("2026-08-05T00:00:00Z"), "{next}");
    }

    #[test]
    fn a_range_may_pass_midnight() {
        let inside =
            |after, before, wanted: &Days, now| paris().between(time(after), time(before), wanted, moment(now));
        let every = Days::default();
        assert!(inside("08:00", "18:00", &every, "2026-01-05T07:00:00Z"));
        assert!(!inside("08:00", "18:00", &every, "2026-01-05T17:00:00Z"));
        assert!(inside("22:00", "06:00", &every, "2026-01-05T21:00:00Z"));
        assert!(inside("22:00", "06:00", &every, "2026-01-05T04:59:00Z"));
        assert!(!inside("22:00", "06:00", &every, "2026-01-05T05:00:00Z"));
        // Lundi à 3 h appartient à la nuit de dimanche.
        assert!(inside("22:00", "06:00", &days(json!(["sunday"])), "2026-01-05T02:00:00Z"));
        assert!(!inside("22:00", "06:00", &days(json!(["monday"])), "2026-01-05T02:00:00Z"));
    }
}
