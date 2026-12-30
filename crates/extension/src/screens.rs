//! Les écrans décrits par une extension, vérifiés avant d'être montrés.

use std::collections::BTreeMap;

use rusty_home_model::Capability;
use serde::Serialize;
use tokio::sync::oneshot;

use crate::InvalidManifest;
use crate::cards::clean;
use crate::manifest::well_named;
use crate::runtime::bindings::rusty_home::extension::{screens, types};
use screens::Refusal;

const MAX_TEXT: usize = 200;
const MAX_VALUE: usize = 1000;
const MAX_SETTINGS: usize = 12;
const MAX_CONTROLS: usize = 6;
const MAX_SEGMENTS: usize = 8;
const MAX_OPTIONS: usize = 2000;
const MAX_SECTIONS: usize = 12;
const MAX_CONTENTS: usize = 6;
const MAX_BARS: usize = 60;
const MAX_SHARES: usize = 2000;
const MAX_POINTS: usize = 1000;
/// Un nombre plus grand perdrait des chiffres dans l'interface.
const MAX_NUMBER: i64 = 1 << 53;
/// Visites en attente d'une réponse.
const MAX_WAITING: usize = 32;
/// Le fuseau horaire voyage avec les réglages.
const ZONE: &str = "zone";

/// Ce qui règle un écran, choisi par la personne qui le regarde.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Settings(BTreeMap<String, String>);

impl TryFrom<Vec<(String, String)>> for Settings {
    type Error = InvalidManifest;

    fn try_from(written: Vec<(String, String)>) -> Result<Self, InvalidManifest> {
        let mut settings = BTreeMap::new();
        for (name, value) in written {
            let fits = settings.len() < MAX_SETTINGS && value.chars().count() <= MAX_VALUE && name != ZONE;
            if !fits || settings.insert(well_named(name)?, value).is_some() {
                return Err(InvalidManifest::Id);
            }
        }
        Ok(Self(settings))
    }
}

/// Une demande d'écran, et où porter la réponse.
pub(crate) struct Visit {
    pub(crate) screen: String,
    pub(crate) settings: Settings,
    pub(crate) zone: String,
    pub(crate) now_s: i64,
    pub(crate) reply: oneshot::Sender<Page>,
}

/// Les visites que l'extension n'a pas encore servies.
#[derive(Default)]
pub(crate) struct Visits {
    next: u64,
    waiting: BTreeMap<u64, oneshot::Sender<Page>>,
}

impl Visits {
    /// Retient une visite. Rend `None` s'il y en a déjà trop.
    pub(crate) fn open(&mut self, Visit { screen, settings, zone, now_s, reply }: Visit) -> Option<types::Visit> {
        self.waiting.retain(|_, reply| !reply.is_closed());
        if self.waiting.len() >= MAX_WAITING {
            return None;
        }
        self.next += 1;
        self.waiting.insert(self.next, reply);
        let settings = settings.0.into_iter().map(|(name, value)| types::Setting { name, value }).collect();
        Some(types::Visit { id: self.next, screen, settings, zone, now_s })
    }

    pub(crate) fn answer(&mut self, visit: u64, page: screens::Page) -> Result<(), Refusal> {
        // Après un refus, la réponse abandonnée prévient tout de suite la personne.
        let reply = self.waiting.remove(&visit).ok_or(Refusal::Gone)?;
        reply.send(checked(page)?).map_err(|_| Refusal::Gone)
    }
}

/// Un écran vérifié. L'interface le dessine, l'extension n'en donne que le contenu.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    text: Option<String>,
    now: Option<LiveTotal>,
    controls: Vec<Control>,
    arrangement: Arrangement,
    sections: Vec<Section>,
    note: Option<String>,
    settings: Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct LiveTotal {
    label: String,
    capability: Capability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Arrangement {
    Aside,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Unit {
    Temperature,
    Humidity,
    Power,
    Energy,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "control", rename_all = "snake_case")]
enum Control {
    Segments(Choice),
    Menu(Choice),
    Steps {
        title: String,
        previous_label: String,
        previous: Option<Settings>,
        next_label: String,
        next: Option<Settings>,
    },
    Remove {
        label: String,
        settings: Settings,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Choice {
    label: String,
    setting: String,
    value: Option<String>,
    options: Vec<One>,
    also: Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct One {
    value: String,
    label: String,
    group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Section {
    title: Option<String>,
    label: String,
    controls: Vec<Control>,
    contents: Vec<Content>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "content", rename_all = "snake_case")]
enum Content {
    Text {
        text: String,
    },
    Figure {
        value: String,
        detail: String,
    },
    Bars {
        label: String,
        unit: Unit,
        bars: Vec<Bar>,
    },
    Ranking {
        unit: Unit,
        shares: Vec<Share>,
    },
    Curve {
        label: String,
        unit: Unit,
        start_s: i64,
        end_s: i64,
        step_s: u32,
        /// Début, puis valeurs la plus basse, moyenne et la plus haute.
        points: Vec<(i64, i64, i64, i64)>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Bar {
    name: String,
    mark: Option<String>,
    value: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Share {
    name: String,
    detail: Option<String>,
    value: i64,
}

fn text(written: &str) -> Result<String, Refusal> {
    let text = clean(written);
    if text.chars().count() > MAX_TEXT { Err(Refusal::TooLong) } else { Ok(text) }
}

fn named(written: &str) -> Result<String, Refusal> {
    let text = text(written)?;
    if text.is_empty() { Err(Refusal::Empty) } else { Ok(text) }
}

fn maybe(written: Option<String>) -> Result<Option<String>, Refusal> {
    written.as_deref().map(named).transpose()
}

fn number(value: i64) -> Result<i64, Refusal> {
    if (-MAX_NUMBER..=MAX_NUMBER).contains(&value) { Ok(value) } else { Err(Refusal::Invalid) }
}

/// Une quantité, jamais sous zéro.
fn quantity(value: i64) -> Result<i64, Refusal> {
    if value < 0 { Err(Refusal::Invalid) } else { number(value) }
}

/// Vérifie chaque élément d'une liste, si elle n'est pas trop longue.
fn each<T, U>(list: Vec<T>, most: usize, check: impl Fn(T) -> Result<U, Refusal>) -> Result<Vec<U>, Refusal> {
    if list.len() > most { Err(Refusal::TooMany) } else { list.into_iter().map(check).collect() }
}

fn settings(written: Vec<types::Setting>) -> Result<Settings, Refusal> {
    if written.len() > MAX_SETTINGS {
        return Err(Refusal::TooMany);
    }
    if written.iter().any(|setting| setting.value.chars().count() > MAX_VALUE) {
        return Err(Refusal::TooLong);
    }
    let written: Vec<_> = written.into_iter().map(|setting| (setting.name, setting.value)).collect();
    written.try_into().map_err(|_| Refusal::Invalid)
}

fn choice(choice: screens::Choice, most: usize) -> Result<Choice, Refusal> {
    let screens::Choice { label, setting, value, options, also } = choice;
    if setting == ZONE {
        return Err(Refusal::Invalid);
    }
    let options = each(options, most, |screens::One { value, label, group }| {
        if value.chars().count() > MAX_VALUE {
            return Err(Refusal::TooLong);
        }
        Ok(One { value, label: named(&label)?, group: maybe(group)? })
    })?;
    // Deux choix de même valeur ne se distingueraient plus.
    let mut values: Vec<_> = options.iter().map(|one| &one.value).collect();
    values.sort_unstable();
    if values.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Refusal::Invalid);
    }
    let setting = well_named(setting).map_err(|_| Refusal::Invalid)?;
    let value = value.filter(|value| options.iter().any(|one| one.value == *value));
    Ok(Choice { label: named(&label)?, setting, value, options, also: settings(also)? })
}

fn control(control: screens::Control) -> Result<Control, Refusal> {
    Ok(match control {
        screens::Control::Segments(segments) => Control::Segments(choice(segments, MAX_SEGMENTS)?),
        screens::Control::Menu(menu) => Control::Menu(choice(menu, MAX_OPTIONS)?),
        screens::Control::Steps(screens::Steps { title, previous_label, previous, next_label, next }) => {
            Control::Steps {
                title: named(&title)?,
                previous_label: named(&previous_label)?,
                previous: previous.map(settings).transpose()?,
                next_label: named(&next_label)?,
                next: next.map(settings).transpose()?,
            }
        }
        screens::Control::Remove(screens::Removal { label, settings: changed }) => {
            Control::Remove { label: named(&label)?, settings: settings(changed)? }
        }
    })
}

fn unit(unit: screens::Unit) -> Unit {
    match unit {
        screens::Unit::Temperature => Unit::Temperature,
        screens::Unit::Humidity => Unit::Humidity,
        screens::Unit::Power => Unit::Power,
        screens::Unit::Energy => Unit::Energy,
    }
}

fn curve(curve: screens::Curve) -> Result<Content, Refusal> {
    let screens::Curve { label, unit: measured, start_s, end_s, step_s, points } = curve;
    if number(start_s)? >= number(end_s)? || step_s == 0 {
        return Err(Refusal::Invalid);
    }
    let points = each(points, MAX_POINTS, |screens::Point { at_s, low, mean, high }| {
        let ordered = low <= mean && mean <= high && (start_s..=end_s).contains(&at_s);
        if ordered { Ok((at_s, number(low)?, mean, number(high)?)) } else { Err(Refusal::Invalid) }
    })?;
    if !points.is_sorted_by(|a, b| a.0 < b.0) {
        return Err(Refusal::Invalid);
    }
    Ok(Content::Curve { label: named(&label)?, unit: unit(measured), start_s, end_s, step_s, points })
}

fn content(content: screens::Content) -> Result<Content, Refusal> {
    Ok(match content {
        screens::Content::Text(written) => Content::Text { text: named(&written)? },
        screens::Content::Figure(screens::Figure { value, detail }) => {
            Content::Figure { value: named(&value)?, detail: text(&detail)? }
        }
        screens::Content::Bars(screens::Bars { label, unit: measured, bars }) => {
            if bars.is_empty() {
                return Err(Refusal::Empty);
            }
            let bars = each(bars, MAX_BARS, |screens::Bar { name, mark, value }| {
                Ok(Bar { name: named(&name)?, mark: maybe(mark)?, value: quantity(value)? })
            })?;
            Content::Bars { label: named(&label)?, unit: unit(measured), bars }
        }
        screens::Content::Ranking(screens::Ranking { unit: measured, shares }) => {
            let shares = each(shares, MAX_SHARES, |screens::Share { name, detail, value }| {
                Ok(Share { name: named(&name)?, detail: maybe(detail)?, value: quantity(value)? })
            })?;
            if !shares.is_sorted_by(|a, b| a.value >= b.value) {
                return Err(Refusal::Invalid);
            }
            Content::Ranking { unit: unit(measured), shares }
        }
        screens::Content::Curve(drawn) => curve(drawn)?,
    })
}

fn section(section: screens::Section) -> Result<Section, Refusal> {
    let screens::Section { title, label, controls, contents } = section;
    Ok(Section {
        title: maybe(title)?,
        label: named(&label)?,
        controls: each(controls, MAX_CONTROLS, control)?,
        contents: each(contents, MAX_CONTENTS, content)?,
    })
}

fn checked(page: screens::Page) -> Result<Page, Refusal> {
    let screens::Page { text, now, controls, arrangement, sections, note, settings: kept } = page;
    let now = now.map(|screens::LiveTotal { label, capability }| match capability {
        types::Capability::Consumption => Ok(LiveTotal { label: named(&label)?, capability: Capability::Consumption }),
        _ => Err(Refusal::Invalid),
    });
    Ok(Page {
        text: maybe(text)?,
        now: now.transpose()?,
        controls: each(controls, MAX_CONTROLS, control)?,
        arrangement: match arrangement {
            screens::Arrangement::Aside => Arrangement::Aside,
            screens::Arrangement::Grid => Arrangement::Grid,
        },
        sections: each(sections, MAX_SECTIONS, section)?,
        note: maybe(note)?,
        settings: settings(kept)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(name: &str, value: &str) -> types::Setting {
        types::Setting { name: name.into(), value: value.into() }
    }

    fn page() -> screens::Page {
        let one = |value: &str| screens::One { value: value.into(), label: value.into(), group: None };
        let span = screens::Choice {
            label: "Durée".into(),
            setting: "span".into(),
            value: Some("day".into()),
            options: vec![one("day"), one("week")],
            also: vec![setting("back", "")],
        };
        let point = |at_s| screens::Point { at_s, low: 1, mean: 2, high: 3 };
        let curve = screens::Curve {
            label: "Salon".into(),
            unit: screens::Unit::Temperature,
            start_s: 0,
            end_s: 600,
            step_s: 300,
            points: vec![point(0), point(300)],
        };
        let bar = screens::Bar { name: "Lundi".into(), mark: None, value: 5 };
        let bars = screens::Bars { label: "Semaine".into(), unit: screens::Unit::Energy, bars: vec![bar] };
        screens::Page {
            text: None,
            now: None,
            controls: vec![screens::Control::Segments(span)],
            arrangement: screens::Arrangement::Grid,
            sections: vec![screens::Section {
                title: None,
                label: "Salon".into(),
                controls: Vec::new(),
                contents: vec![screens::Content::Curve(curve), screens::Content::Bars(bars)],
            }],
            note: None,
            settings: vec![setting("span", "day")],
        }
    }

    fn refused(change: fn(&mut screens::Page)) -> Refusal {
        let mut changed = page();
        change(&mut changed);
        checked(changed).unwrap_err()
    }

    fn span(page: &mut screens::Page) -> &mut screens::Choice {
        let screens::Control::Segments(choice) = &mut page.controls[0] else { unreachable!() };
        choice
    }

    fn salon(page: &mut screens::Page) -> &mut screens::Curve {
        let screens::Content::Curve(curve) = &mut page.sections[0].contents[0] else { unreachable!() };
        curve
    }

    #[test]
    fn a_page_has_bounds() {
        assert!(checked(page()).is_ok());
        assert_eq!(refused(|page| page.text = Some("é".repeat(201))), Refusal::TooLong);
        assert_eq!(refused(|page| page.sections[0].label = " ".into()), Refusal::Empty);
        assert_eq!(refused(|page| page.sections = vec![page.sections[0].clone(); 13]), Refusal::TooMany);
        assert_eq!(refused(|page| page.settings = vec![setting("Span", "")]), Refusal::Invalid);
        assert_eq!(refused(|page| page.settings = vec![setting("zone", "UTC")]), Refusal::Invalid);
        assert_eq!(refused(|page| page.settings = vec![setting("a", &"a".repeat(1001))]), Refusal::TooLong);
        assert_eq!(refused(|page| span(page).options[1].value = "day".into()), Refusal::Invalid);
        assert_eq!(refused(|page| span(page).options = vec![span(page).options[0].clone(); 9]), Refusal::TooMany);
        assert_eq!(refused(|page| salon(page).points.reverse()), Refusal::Invalid);
        assert_eq!(refused(|page| salon(page).points[0].low = 9), Refusal::Invalid);
        assert_eq!(refused(|page| salon(page).end_s = 0), Refusal::Invalid);
        assert_eq!(refused(|page| salon(page).points[1].high = i64::MAX), Refusal::Invalid);
        let lock = |page: &mut screens::Page| {
            page.now = Some(screens::LiveTotal { label: "A".into(), capability: types::Capability::Lock });
        };
        assert_eq!(refused(lock), Refusal::Invalid);
    }

    #[test]
    fn a_visit_is_answered_once() {
        let mut visits = Visits::default();
        let mut visit = || {
            let (reply, answer) = oneshot::channel();
            let settings = Settings::try_from(vec![("span".into(), "week".into())]).unwrap();
            let visit = Visit { screen: "a".into(), settings, zone: "UTC".into(), now_s: 0, reply };
            (visits.open(visit), answer)
        };
        let (first, mut answer) = visit();
        let (second, mut refused) = visit();
        let id = first.unwrap().id;
        assert_eq!(visits.answer(id, page()), Ok(()));
        assert!(answer.try_recv().is_ok());
        assert_eq!(visits.answer(id, page()), Err(Refusal::Gone));
        let wrong = screens::Page { text: Some(String::new()), ..page() };
        assert_eq!(visits.answer(second.unwrap().id, wrong), Err(Refusal::Empty));
        assert_eq!(refused.try_recv(), Err(oneshot::error::TryRecvError::Closed));
    }
}
