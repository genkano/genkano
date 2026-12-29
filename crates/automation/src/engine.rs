use std::collections::{BTreeMap, VecDeque};

use jiff::{SignedDuration, Timestamp};
use rusty_home_model::{Capability, Command, DeviceId, Event, EventKind, State};
use serde::{Deserialize, Serialize};

use crate::calendar::Calendar;
use crate::definition::{Action, Automation, Condition, Mode, Trigger};
use crate::pending::{Alarm, Paused, Pending};
use crate::scene::{Scene, SceneId};
use crate::trace::{Done, Origin, Outcome, Problem, Trace, Traces, Verdict};
use crate::trial::{self, Trial, Unplayable};

/// Au-delà de `BURST` lancements en `BURST_MS`, deux automatisations se
/// répondent sans fin.
const BURST: usize = 100;
const BURST_MS: u64 = 10_000;
/// Au-delà, l'horloge a été réglée ou la machine a dormi.
const CLOCK_JUMP: SignedDuration = SignedDuration::from_secs(60);
/// L'attente la plus longue quand un horaire est prévu, pour voir ces sauts.
const CLOCK_CHECK_MS: u64 = 60_000;

/// Identifie une automatisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AutomationId(pub i64);

/// Le moment présent.
#[derive(Debug, Clone, Copy)]
pub struct Now {
    /// Des millisecondes depuis une origine quelconque, qui ne reculent jamais.
    /// Les durées s'y mesurent.
    pub ms: u64,
    /// La date et l'heure, qui peuvent changer brusquement.
    pub wall: Timestamp,
}

/// Ce que le moteur consulte dans la maison.
pub trait House {
    /// La dernière valeur connue, même si l'appareil est muet.
    fn state(&self, device: &DeviceId, capability: Capability) -> Option<State>;
    /// L'appareil est joignable, ou `None` s'il est inconnu.
    fn available(&self, device: &DeviceId) -> Option<bool>;
    /// Quelqu'un est à la maison, ou `None` si personne ne le dit.
    fn occupied(&self) -> Option<bool>;
    /// Cherche une scène.
    fn scene(&self, id: SceneId) -> Option<&Scene>;
}

/// Pourquoi un déclenchement n'a rien lancé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// L'automatisation est déjà en cours et son mode n'en permet pas plus.
    Busy,
    /// Elle s'est lancée trop souvent. Annoncé une fois par épisode.
    TooOften,
}

/// Ce que le moteur demande ou annonce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Une exécution commence.
    Started(AutomationId),
    /// Un déclenchement n'a rien lancé.
    Skipped(AutomationId, Skip),
    /// La scène demandée n'existe plus.
    MissingScene(AutomationId, SceneId),
    /// Une commande est à envoyer.
    Command {
        /// L'automatisation qui la demande.
        automation: AutomationId,
        /// L'action qui la donne, à rendre à [`Engine::failed`].
        origin: Origin,
        /// L'appareil visé.
        device: DeviceId,
        /// L'ordre donné.
        command: Command,
    },
}

/// Ce que consulte une exécution.
pub(crate) struct Around<'a, H> {
    pub house: &'a H,
    pub calendar: &'a Calendar,
    pub now: Now,
}

/// Une étape, une fois les « si » mis à plat. Une exécution se résume ainsi à
/// un numéro d'étape.
enum Step {
    Command(DeviceId, Command),
    Scene(SceneId),
    Wait(u64),
    /// Saute à cette étape si la condition n'est pas vraie.
    Unless(Condition, usize),
    Jump(usize),
}

/// Chaque étape garde le numéro de son action, `count` les compte.
fn flatten(actions: &[Action], steps: &mut Vec<(usize, Step)>, count: &mut usize) {
    for action in actions {
        let number = *count;
        *count += 1;
        match action {
            Action::Command { device, command } => steps.push((number, Step::Command(device.clone(), *command))),
            Action::Scene { scene } => steps.push((number, Step::Scene(*scene))),
            Action::Wait { seconds } => steps.push((number, Step::Wait(seconds.as_ms()))),
            Action::If { condition, then, otherwise } => {
                let test = steps.len();
                steps.push((number, Step::Jump(0)));
                flatten(then, steps, count);
                let end = steps.len();
                steps.push((number, Step::Jump(0)));
                steps[test].1 = Step::Unless(condition.clone(), steps.len());
                flatten(otherwise, steps, count);
                steps[end].1 = Step::Jump(steps.len());
            }
        }
    }
}

/// `None` si une valeur nécessaire est inconnue.
fn holds(condition: &Condition, around: &Around<'_, impl House>) -> Option<bool> {
    let Around { house, calendar, now } = around;
    match condition {
        Condition::State { device, test } => {
            let value = house.state(device, test.state().capability())?;
            house.available(device)?.then(|| test.passes(value))
        }
        Condition::Time { after, before, days } => Some(calendar.between(*after, *before, days, now.wall)),
        Condition::Sun { up } => calendar.sun_is_up(now.wall).map(|is_up| is_up == *up),
        Condition::Presence { home } => house.occupied().map(|occupied| occupied == *home),
        Condition::All { conditions } => decide(conditions, around, false),
        Condition::Any { conditions } => decide(conditions, around, true),
        Condition::Not { condition } => holds(condition, around).map(|held| !held),
    }
}

/// Une seule condition égale à `decisive` suffit à trancher.
fn decide(conditions: &[Condition], around: &Around<'_, impl House>, decisive: bool) -> Option<bool> {
    let mut result = Some(!decisive);
    for condition in conditions {
        match holds(condition, around) {
            Some(held) if held == decisive => return Some(decisive),
            Some(_) => {}
            None => result = None,
        }
    }
    result
}

/// Le résultat d'une condition, puis de tout ce qu'elle contient.
fn explain(condition: &Condition, around: &Around<'_, impl House>, out: &mut Vec<Verdict>) {
    let value = match condition {
        Condition::State { device, test } => around.house.state(device, test.state().capability()),
        _ => None,
    };
    out.push(Verdict { held: holds(condition, around), value });
    match condition {
        Condition::All { conditions } | Condition::Any { conditions } => {
            conditions.iter().for_each(|condition| explain(condition, around, out));
        }
        Condition::Not { condition } => explain(condition, around, out),
        Condition::State { .. } | Condition::Time { .. } | Condition::Sun { .. } | Condition::Presence { .. } => {}
    }
}

/// Un changement que suivent les déclencheurs.
#[derive(Clone, Copy)]
enum Change<'a> {
    Event(&'a Event),
    Presence(bool),
}

/// Le prochain passage d'un horaire, ou `None` pour un autre déclencheur.
pub(crate) fn next_passage(trigger: &Trigger, calendar: &Calendar, after: Timestamp) -> Option<Timestamp> {
    match trigger {
        Trigger::Time { at, days } => calendar.next_time(*at, days, after),
        Trigger::Sun { event, offset_min, days } => calendar.next_sun(*event, *offset_min, days, after),
        Trigger::State { .. } | Trigger::Action { .. } | Trigger::Availability { .. } | Trigger::Presence { .. } => {
            None
        }
    }
}

/// Le suivi d'un déclencheur.
struct Watch {
    /// Le dernier résultat du test, ou `None` avant la première valeur.
    met: Option<bool>,
    /// Le moment où le test aura été vrai assez longtemps.
    due: Option<Alarm>,
    /// Le prochain passage d'un horaire.
    next: Option<Timestamp>,
}

impl Watch {
    fn new(trigger: &Trigger, around: &Around<'_, impl House>) -> Self {
        let Around { house, calendar, now } = around;
        let met = match trigger {
            Trigger::State { device, test, .. } => {
                house.state(device, test.state().capability()).map(|value| test.passes(value))
            }
            Trigger::Availability { device, available, .. } => house.available(device).map(|now| now == *available),
            Trigger::Presence { home, .. } => house.occupied().map(|occupied| occupied == *home),
            Trigger::Action { .. } | Trigger::Time { .. } | Trigger::Sun { .. } => None,
        };
        Self { met, due: None, next: next_passage(trigger, calendar, now.wall) }
    }

    /// Indique si le déclencheur se lance maintenant.
    fn observe(&mut self, trigger: &Trigger, change: Change<'_>, now: Now) -> bool {
        let (met, held) = match (trigger, change) {
            (Trigger::Presence { home, held_s }, Change::Presence(occupied)) => (occupied == *home, held_s),
            (Trigger::Action { device, action }, Change::Event(event)) => {
                return *device == event.device
                    && matches!(&event.kind, EventKind::ActionTriggered(done) if done == action);
            }
            (Trigger::State { device, test, held_s }, Change::Event(event)) if *device == event.device => {
                match event.kind {
                    EventKind::StateChanged(state) if test.state().capability() == state.capability() => {
                        (test.passes(state), held_s)
                    }
                    _ => return false,
                }
            }
            (Trigger::Availability { device, available, held_s }, Change::Event(event)) if *device == event.device => {
                match event.kind {
                    EventKind::AvailabilityChanged(current) => (current == *available, held_s),
                    _ => return false,
                }
            }
            _ => return false,
        };
        let before = self.met.replace(met);
        if !met {
            self.due = None;
        }
        if !met || before != Some(false) {
            return false;
        }
        self.due = held.map(|held| Alarm::new(now, held.as_ms()));
        self.due.is_none()
    }
}

/// Une exécution en attente.
pub(crate) struct Run {
    pub trace: u64,
    pub step: usize,
    pub wake: Alarm,
}

pub(crate) struct Loaded {
    automation: Automation,
    steps: Vec<(usize, Step)>,
    watches: Vec<Watch>,
    pub runs: Vec<Run>,
    /// Déclenchements gardés pour plus tard, en mode `Queued`.
    waiting: usize,
    /// Les derniers lancements.
    starts: VecDeque<u64>,
    /// L'excès de lancements est déjà annoncé.
    overrun: bool,
    pub traces: Traces,
}

impl Loaded {
    pub fn new(automation: Automation, around: &Around<'_, impl House>) -> Self {
        let mut steps = Vec::new();
        flatten(&automation.actions, &mut steps, &mut 0);
        let watches = automation.triggers.iter().map(|trigger| Watch::new(trigger, around)).collect();
        Self {
            automation,
            steps,
            watches,
            runs: Vec::new(),
            waiting: 0,
            starts: VecDeque::new(),
            overrun: false,
            traces: Traces::default(),
        }
    }

    /// `index` est le numéro du déclencheur.
    fn trigger(&mut self, id: AutomationId, index: usize, around: &Around<'_, impl House>, out: &mut Vec<Effect>) {
        let mut conditions = Vec::new();
        self.automation.conditions.iter().for_each(|condition| explain(condition, around, &mut conditions));
        let mut note =
            |outcome| self.traces.add(around.now.wall, Some(index), std::mem::take(&mut conditions), outcome);
        if decide(&self.automation.conditions, around, false) != Some(true) {
            note(Outcome::Blocked);
            return;
        }
        let running = self.runs.len();
        let allowed = match self.automation.mode {
            Mode::Single => running == 0,
            Mode::Restart => true,
            Mode::Parallel { max } => running < usize::from(max),
            Mode::Queued { max } if running > 0 => {
                if running + self.waiting < usize::from(max) {
                    self.waiting += 1;
                    note(Outcome::Queued);
                    return;
                }
                false
            }
            Mode::Queued { .. } => true,
        };
        if allowed {
            let trace = note(Outcome::Running);
            self.start(id, trace, around, out);
        } else {
            note(Outcome::Busy);
            out.push(Effect::Skipped(id, Skip::Busy));
        }
    }

    /// Lance un déclencheur pour un essai. `forced` passe outre les conditions.
    pub fn play(
        &mut self,
        id: AutomationId,
        index: usize,
        forced: bool,
        around: &Around<'_, impl House>,
        out: &mut Vec<Effect>,
    ) {
        let mut conditions = Vec::new();
        self.automation.conditions.iter().for_each(|condition| explain(condition, around, &mut conditions));
        let allowed = forced || decide(&self.automation.conditions, around, false) == Some(true);
        let outcome = if allowed { Outcome::Running } else { Outcome::Blocked };
        let trace = self.traces.add(around.now.wall, Some(index), conditions, outcome);
        if allowed {
            self.advance(id, trace, 0, around, out);
        }
    }

    fn start(&mut self, id: AutomationId, trace: u64, around: &Around<'_, impl House>, out: &mut Vec<Effect>) {
        let now_ms = around.now.ms;
        while self.starts.front().is_some_and(|&start| start + BURST_MS <= now_ms) {
            self.starts.pop_front();
        }
        if self.starts.len() >= BURST {
            if !self.overrun {
                out.push(Effect::Skipped(id, Skip::TooOften));
                self.traces.end(trace, Outcome::TooOften);
            } else {
                self.traces.forget(trace);
            }
            self.overrun = true;
            return;
        }
        self.overrun = false;
        self.starts.push_back(now_ms);
        if self.automation.mode == Mode::Restart {
            self.runs.drain(..).for_each(|run| self.traces.end(run.trace, Outcome::Interrupted));
        }
        out.push(Effect::Started(id));
        self.advance(id, trace, 0, around, out);
    }

    /// Suit les étapes jusqu'à la prochaine attente ou la fin.
    pub fn advance(
        &mut self,
        id: AutomationId,
        trace: u64,
        mut step: usize,
        around: &Around<'_, impl House>,
        out: &mut Vec<Effect>,
    ) {
        let at_ms = around.now.wall.as_millisecond();
        while let Some((action, current)) = self.steps.get(step) {
            step += 1;
            let origin = Origin { trace, action: *action };
            let mut done =
                Done { action: *action, at_ms, until_ms: None, conditions: Vec::new(), problems: Vec::new() };
            match current {
                Step::Command(device, command) => {
                    out.push(Effect::Command { automation: id, origin, device: device.clone(), command: *command });
                }
                Step::Scene(scene) => match around.house.scene(*scene) {
                    None => {
                        done.problems.push(Problem { device: None, reason: "cette scène n'existe plus".into() });
                        out.push(Effect::MissingScene(id, *scene));
                    }
                    Some(scene) => out.extend(scene.commands().iter().map(|item| Effect::Command {
                        automation: id,
                        origin,
                        device: item.device.clone(),
                        command: item.command,
                    })),
                },
                Step::Wait(duration) => {
                    let wake = Alarm::new(around.now, *duration);
                    done.until_ms = Some(wake.until.as_millisecond());
                    self.traces.step(trace, done);
                    self.runs.push(Run { trace, step, wake });
                    return;
                }
                Step::Unless(condition, target) => {
                    explain(condition, around, &mut done.conditions);
                    if holds(condition, around) != Some(true) {
                        step = *target;
                    }
                }
                Step::Jump(target) => {
                    step = *target;
                    continue;
                }
            }
            self.traces.step(trace, done);
        }
        self.traces.end(trace, Outcome::Finished);
    }

    fn tick(&mut self, id: AutomationId, around: &Around<'_, impl House>, out: &mut Vec<Effect>) {
        let Now { ms, wall } = around.now;
        for index in 0..self.watches.len() {
            let watch = &mut self.watches[index];
            let passed = watch.next.is_some_and(|next| next <= wall);
            if passed {
                watch.next = next_passage(&self.automation.triggers[index], around.calendar, wall);
            }
            if passed || watch.due.take_if(|due| due.at <= ms).is_some() {
                self.trigger(id, index, around, out);
            }
        }
        // La plus ancienne d'abord. Une exécution qui continue attend au moins
        // une seconde de plus : la boucle se termine.
        while let Some(index) = self.runs.iter().position(|run| run.wake.at <= ms) {
            let run = self.runs.remove(index);
            self.advance(id, run.trace, run.step, around, out);
        }
        while self.waiting > 0 && self.runs.is_empty() {
            self.waiting -= 1;
            // Sans trace, l'attente date d'avant un redémarrage.
            let trace = match self.traces.queued() {
                Some(trace) => trace,
                None => self.traces.add(around.now.wall, None, Vec::new(), Outcome::Running),
            };
            self.traces.end(trace, Outcome::Running);
            self.start(id, trace, around, out);
        }
    }

    fn alarms(&mut self) -> impl Iterator<Item = &mut Alarm> {
        self.runs
            .iter_mut()
            .map(|run| &mut run.wake)
            .chain(self.watches.iter_mut().filter_map(|watch| watch.due.as_mut()))
    }

    fn pending(&self) -> Pending {
        let runs = self.runs.iter().map(|run| Paused { index: run.step, until: run.wake.until }).collect();
        let held = self.watches.iter().enumerate();
        let held = held.filter_map(|(index, watch)| Some(Paused { index, until: watch.due?.until })).collect();
        Pending { runs, held, waiting: self.waiting }
    }

    fn restore(&mut self, pending: Pending, now: Now) {
        let max = match self.automation.mode {
            Mode::Single | Mode::Restart => 1,
            Mode::Queued { max } | Mode::Parallel { max } => usize::from(max),
        };
        for Paused { index, until } in pending.runs.into_iter().take(max) {
            // Une exécution n'attend jamais ailleurs que juste après cette étape.
            let before = index.checked_sub(1).and_then(|before| self.steps.get(before));
            if let Some((_, Step::Wait(duration))) = before
                && let Some(wake) = Alarm::restored(until, *duration, now)
            {
                let trace = self.traces.add(now.wall, None, Vec::new(), Outcome::Running);
                self.runs.push(Run { trace, step: index, wake });
            }
        }
        if let Mode::Queued { .. } = self.automation.mode {
            self.waiting = pending.waiting.min(max.saturating_sub(self.runs.len()));
        }
        for Paused { index, until } in pending.held {
            let trigger = self.automation.triggers.get(index);
            let (Some(watch), Some(trigger)) = (self.watches.get_mut(index), trigger) else { continue };
            if let Trigger::State { held_s: Some(held), .. }
            | Trigger::Availability { held_s: Some(held), .. }
            | Trigger::Presence { held_s: Some(held), .. } = trigger
            {
                watch.due = Alarm::restored(until, held.as_ms(), now);
                // Le test était vrai. S'il ne l'est plus, la première valeur l'annulera.
                watch.met = Some(true);
            }
        }
    }

    /// Prévoit de nouveau les horaires, en oubliant ceux déjà passés.
    fn reschedule(&mut self, calendar: &Calendar, wall: Timestamp) {
        for (watch, trigger) in self.watches.iter_mut().zip(&self.automation.triggers) {
            watch.next = next_passage(trigger, calendar, wall);
        }
    }

    fn next_wake(&self, now: Now) -> Option<u64> {
        let passages = self.watches.iter().filter_map(|watch| watch.next).map(|next| {
            // Une milliseconde de plus : un réveil trop tôt ne servirait à rien.
            let left = next.duration_since(now.wall).as_millis().max(0) + 1;
            now.ms + u64::try_from(left).unwrap_or(u64::MAX).min(CLOCK_CHECK_MS)
        });
        let dues = self.watches.iter().filter_map(|watch| watch.due);
        let alarms = dues.chain(self.runs.iter().map(|run| run.wake));
        alarms.map(|alarm| alarm.at).chain(passages).min()
    }
}

/// Le moteur et ses exécutions en cours.
#[derive(Default)]
pub struct Engine {
    loaded: BTreeMap<AutomationId, Loaded>,
    calendar: Calendar,
    /// Le dernier moment connu.
    last: Option<Now>,
}

impl Engine {
    /// Change l'heure locale et l'endroit, et prévoit de nouveau les horaires.
    pub fn set_calendar(&mut self, calendar: Calendar, now: Now) {
        self.calendar = calendar;
        self.last = Some(now);
        for loaded in self.loaded.values_mut() {
            loaded.reschedule(&self.calendar, now.wall);
        }
    }

    /// Ajoute ou remplace une automatisation. Ses exécutions en cours
    /// s'arrêtent, sauf si rien n'a changé.
    pub fn set(&mut self, id: AutomationId, automation: Automation, now: Now, house: &impl House) {
        self.follow_clock(now);
        if self.loaded.get(&id).is_none_or(|known| known.automation != automation) {
            let around = Around { house, calendar: &self.calendar, now };
            let mut loaded = Loaded::new(automation, &around);
            // Des traces n'ont de sens qu'avec les phrases qu'elles suivent.
            if let Some(known) = self.loaded.remove(&id).filter(|known| known.automation.reads_like(&loaded.automation))
            {
                loaded.traces = known.traces;
                loaded.traces.interrupt();
            }
            self.loaded.insert(id, loaded);
        }
    }

    /// Ce que chaque automatisation a en cours, à garder pour un redémarrage.
    pub fn pending(&self) -> BTreeMap<AutomationId, Pending> {
        let all = self.loaded.iter().map(|(&id, loaded)| (id, loaded.pending()));
        all.filter(|(_, pending)| *pending != Pending::default()).collect()
    }

    /// Reprend ce qu'une automatisation avait en cours. Elle attend d'abord
    /// [`Engine::ready`], cinq minutes au plus.
    pub fn restore(&mut self, id: AutomationId, pending: Pending, now: Now) {
        self.follow_clock(now);
        if let Some(loaded) = self.loaded.get_mut(&id).filter(|loaded| loaded.automation.enabled) {
            loaded.restore(pending, now);
        }
    }

    /// Les appareils sont revenus : les attentes gardées continuent, après le
    /// temps d'en recevoir les valeurs.
    pub fn ready(&mut self, now: Now) {
        self.follow_clock(now);
        self.loaded.values_mut().flat_map(Loaded::alarms).for_each(|alarm| alarm.release(now));
    }

    /// Les dernières traces d'une automatisation, de la plus ancienne à la plus
    /// récente, ou `None` si elle n'existe pas. Un redémarrage les oublie.
    pub fn traces(&self, id: AutomationId) -> Option<impl DoubleEndedIterator<Item = &Trace>> {
        self.loaded.get(&id).map(|loaded| loaded.traces.iter())
    }

    /// Joue une automatisation sans rien envoyer ni garder, et raconte la suite.
    /// `refusal` dit pourquoi un appareil n'exécuterait pas une commande.
    pub fn play(
        &self,
        trial: Trial,
        now: Timestamp,
        house: &impl House,
        refusal: impl Fn(&DeviceId, Command) -> Option<String>,
    ) -> Result<Trace, Unplayable> {
        trial::play(trial, now, &self.calendar, house, refusal)
    }

    /// Note qu'un ordre est resté sans effet.
    pub fn failed(&mut self, id: AutomationId, origin: Origin, device: DeviceId, reason: String) {
        if let Some(loaded) = self.loaded.get_mut(&id) {
            loaded.traces.problem(origin, Problem { device: Some(device), reason });
        }
    }

    /// Retire une automatisation et arrête ses exécutions.
    pub fn remove(&mut self, id: AutomationId) {
        self.loaded.remove(&id);
    }

    /// Les automatisations, triées par identifiant.
    pub fn automations(&self) -> impl Iterator<Item = (AutomationId, &Automation)> {
        self.loaded.iter().map(|(&id, loaded)| (id, &loaded.automation))
    }

    /// Suit un changement que `house` contient déjà.
    pub fn event(&mut self, event: &Event, now: Now, house: &impl House) -> Vec<Effect> {
        self.change(Change::Event(event), now, house)
    }

    /// Quelqu'un est à la maison, ou il n'y a plus personne. `house` le sait déjà.
    pub fn presence(&mut self, occupied: bool, now: Now, house: &impl House) -> Vec<Effect> {
        self.change(Change::Presence(occupied), now, house)
    }

    fn change(&mut self, change: Change<'_>, now: Now, house: &impl House) -> Vec<Effect> {
        self.follow_clock(now);
        let around = Around { house, calendar: &self.calendar, now };
        let mut out = Vec::new();
        for (&id, loaded) in enabled(&mut self.loaded) {
            let mut triggered = None;
            for (index, (watch, trigger)) in loaded.watches.iter_mut().zip(&loaded.automation.triggers).enumerate() {
                if watch.observe(trigger, change, now) {
                    triggered.get_or_insert(index);
                }
            }
            // Un même changement ne lance qu'une exécution.
            if let Some(index) = triggered {
                loaded.trigger(id, index, &around, &mut out);
            }
        }
        out
    }

    /// Reprend ce qui devait se passer avant `now`.
    pub fn tick(&mut self, now: Now, house: &impl House) -> Vec<Effect> {
        self.follow_clock(now);
        let around = Around { house, calendar: &self.calendar, now };
        let mut out = Vec::new();
        for (&id, loaded) in enabled(&mut self.loaded) {
            loaded.tick(id, &around, &mut out);
        }
        out
    }

    /// Le moment du prochain [`Engine::tick`] utile, dans l'unité de [`Now::ms`].
    pub fn next_wake(&self) -> Option<u64> {
        let now = self.last?;
        let enabled = self.loaded.values().filter(|loaded| loaded.automation.enabled);
        enabled.filter_map(|loaded| loaded.next_wake(now)).min()
    }

    /// Repère un saut de l'horloge. Les horaires sautés sont perdus : une maison
    /// réveillée à midi n'exécute pas ceux du matin.
    fn follow_clock(&mut self, now: Now) {
        let Some(last) = self.last.replace(now) else { return };
        let passed = SignedDuration::from_millis(i64::try_from(now.ms.saturating_sub(last.ms)).unwrap_or(i64::MAX));
        let jump = now.wall.duration_since(last.wall) - passed;
        if jump.abs() > CLOCK_JUMP {
            for loaded in self.loaded.values_mut() {
                loaded.alarms().for_each(|alarm| alarm.shift(jump));
                loaded.reschedule(&self.calendar, now.wall);
            }
        }
    }
}

fn enabled(loaded: &mut BTreeMap<AutomationId, Loaded>) -> impl Iterator<Item = (&AutomationId, &mut Loaded)> {
    loaded.iter_mut().filter(|(_, loaded)| loaded.automation.enabled)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use rusty_home_model::{Celsius, DeviceStates};
    use serde_json::{Value, json};

    use super::*;

    #[derive(Default)]
    struct Rooms {
        states: BTreeMap<DeviceId, DeviceStates>,
        silent: BTreeSet<DeviceId>,
        occupied: Option<bool>,
        scenes: BTreeMap<SceneId, Scene>,
    }

    impl House for Rooms {
        fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
            self.states.get(device)?.get(capability)
        }

        fn available(&self, device: &DeviceId) -> Option<bool> {
            self.states.contains_key(device).then(|| !self.silent.contains(device))
        }

        fn occupied(&self) -> Option<bool> {
            self.occupied
        }

        fn scene(&self, id: SceneId) -> Option<&Scene> {
            self.scenes.get(&id)
        }
    }

    /// Une maison, un moteur et une horloge que l'essai avance.
    #[derive(Default)]
    struct Stage {
        house: Rooms,
        engine: Engine,
        now_ms: u64,
        /// La date quand `now_ms` vaut zéro, en secondes.
        clock_s: i64,
    }

    impl Stage {
        fn at(clock: &str) -> Self {
            Self { clock_s: clock.parse::<Timestamp>().unwrap().as_second(), ..Self::default() }
        }

        fn now(&self) -> Now {
            let ms = i64::try_from(self.now_ms).unwrap();
            Now { ms: self.now_ms, wall: Timestamp::from_millisecond(self.clock_s * 1000 + ms).unwrap() }
        }

        fn people(&mut self, occupied: bool) -> Vec<Effect> {
            self.house.occupied = Some(occupied);
            self.engine.presence(occupied, self.now(), &self.house)
        }

        fn add(&mut self, id: i64, automation: Value) {
            self.engine.set(AutomationId(id), serde_json::from_value(automation).unwrap(), self.now(), &self.house);
        }

        fn happen(&mut self, device: &str, kind: EventKind) -> Vec<Effect> {
            let device = id(device);
            match &kind {
                EventKind::StateChanged(state) => {
                    self.house.states.entry(device.clone()).or_default().set(*state);
                }
                EventKind::AvailabilityChanged(true) => {
                    self.house.silent.remove(&device);
                }
                EventKind::AvailabilityChanged(false) => {
                    self.house.silent.insert(device.clone());
                }
                _ => {}
            }
            self.engine.event(&Event { at_ms: 0, device, kind }, self.now(), &self.house)
        }

        fn state(&mut self, device: &str, state: State) -> Vec<Effect> {
            self.happen(device, EventKind::StateChanged(state))
        }

        fn press(&mut self) -> Vec<Effect> {
            self.happen("bouton", EventKind::ActionTriggered("single".into()))
        }

        /// Avance comme le serveur, d'un réveil à l'autre.
        fn wait(&mut self, seconds: u64) -> Vec<Effect> {
            let end = self.now_ms + seconds * 1000;
            let mut out = Vec::new();
            while let Some(wake) = self.engine.next_wake().filter(|&wake| wake <= end) {
                self.now_ms = wake;
                out.extend(self.engine.tick(self.now(), &self.house));
            }
            self.now_ms = end;
            out
        }
    }

    fn id(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn turn(device: &str, on: bool) -> Value {
        json!({"do": "command", "device": device, "command": "set_power", "value": on})
    }

    fn is(device: &str, capability: &str, value: bool) -> Value {
        json!({"if": "state", "device": device, "test": {"comparison": "equal", "capability": capability, "value": value}})
    }

    fn on_press(mode: Value, conditions: Value, actions: Value) -> Value {
        let press = json!({"on": "action", "device": "bouton", "action": "single"});
        json!({"name": "Essai", "mode": mode, "triggers": [press], "conditions": conditions, "actions": actions})
    }

    fn on_motion(held_s: Value) -> Value {
        let test = json!({"comparison": "equal", "capability": "occupancy", "value": true});
        let motion = json!({"on": "state", "device": "presence", "test": test, "held_s": held_s});
        json!({"name": "Essai", "triggers": [motion], "actions": [turn("lampe", true)]})
    }

    /// Les commandes, sous la forme « appareil allumé ».
    fn commands(effects: &[Effect]) -> Vec<(&str, bool)> {
        let power = |effect: &Effect| match effect {
            Effect::Command { command: Command::SetPower(on), .. } => Some(*on),
            _ => None,
        };
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Command { device, .. } => Some((device.as_str(), power(effect)?)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_state_triggers_when_it_becomes_true() {
        let mut scene = Stage::default();
        scene.add(1, on_motion(Value::Null));
        assert!(scene.state("presence", State::Occupancy(true)).is_empty(), "la première valeur ne compte pas");
        assert!(scene.state("presence", State::Occupancy(false)).is_empty());
        assert_eq!(commands(&scene.state("presence", State::Occupancy(true))), [("lampe", true)]);
        assert!(scene.state("presence", State::Occupancy(true)).is_empty());
        assert!(scene.state("autre", State::Occupancy(true)).is_empty());
    }

    #[test]
    fn a_new_automation_knows_the_current_state() {
        let mut scene = Stage::default();
        scene.state("presence", State::Occupancy(false));
        scene.add(1, on_motion(Value::Null));
        assert_eq!(commands(&scene.state("presence", State::Occupancy(true))), [("lampe", true)]);
    }

    #[test]
    fn a_threshold_triggers_once_per_crossing() {
        let warm = |tenths| State::Temperature(Celsius::new(tenths).unwrap());
        let mut scene = Stage::default();
        let test = json!({"comparison": "above", "capability": "temperature", "value": 250});
        let trigger = json!({"on": "state", "device": "climat", "test": test});
        scene.add(1, json!({"name": "Chaud", "triggers": [trigger], "actions": [turn("ventilateur", true)]}));
        let started: Vec<_> =
            [240, 250, 251, 260, 249, 255].map(|tenths| scene.state("climat", warm(tenths)).len()).into();
        assert_eq!(started, [0, 0, 2, 0, 0, 2]);
    }

    #[test]
    fn a_held_state_waits_without_interruption() {
        let mut scene = Stage::default();
        scene.state("presence", State::Occupancy(false));
        scene.add(1, on_motion(json!(60)));
        assert!(scene.state("presence", State::Occupancy(true)).is_empty());
        assert!(scene.wait(59).is_empty());
        scene.state("presence", State::Occupancy(false));
        assert!(scene.wait(60).is_empty());
        scene.state("presence", State::Occupancy(true));
        scene.wait(30);
        // Une valeur répétée ne remet pas l'attente à zéro.
        scene.state("presence", State::Occupancy(true));
        assert!(scene.wait(29).is_empty());
        assert_eq!(commands(&scene.wait(1)), [("lampe", true)]);
        assert!(scene.wait(600).is_empty());
    }

    #[test]
    fn silence_is_noticed() {
        let mut scene = Stage::default();
        let silent = json!({"on": "availability", "device": "frigo", "available": false, "held_s": 10});
        scene.add(1, json!({"name": "Muet", "triggers": [silent], "actions": [turn("alarme", true)]}));
        assert!(scene.happen("frigo", EventKind::AvailabilityChanged(false)).is_empty());
        assert!(scene.wait(20).is_empty(), "déjà muet au démarrage");
        scene.happen("frigo", EventKind::AvailabilityChanged(true));
        scene.happen("frigo", EventKind::AvailabilityChanged(false));
        assert_eq!(commands(&scene.wait(10)), [("alarme", true)]);
    }

    #[test]
    fn an_unknown_value_is_neither_true_nor_false() {
        let mut scene = Stage::default();
        let dark = is("jour", "power", false);
        let any = json!({"if": "any", "conditions": [is("force", "power", true), dark]});
        scene.add(1, on_press(json!({"type": "single"}), json!([dark]), json!([turn("a", true)])));
        let not_dark = json!({"if": "not", "condition": dark});
        scene.add(2, on_press(json!({"type": "single"}), json!([not_dark]), json!([turn("b", true)])));
        scene.add(3, on_press(json!({"type": "single"}), json!([any]), json!([turn("c", true)])));
        assert!(scene.press().is_empty());
        scene.state("jour", State::Power(false));
        assert_eq!(commands(&scene.press()), [("a", true), ("c", true)]);
        scene.state("jour", State::Power(true));
        assert_eq!(commands(&scene.press()), [("b", true)]);
        scene.happen("jour", EventKind::AvailabilityChanged(false));
        assert!(scene.press().is_empty());
        scene.state("force", State::Power(true));
        assert_eq!(commands(&scene.press()), [("c", true)]);
    }

    #[test]
    fn steps_follow_each_other_and_branch() {
        let mut scene = Stage::default();
        let nested = json!({"do": "if", "condition": is("x", "power", true),
            "then": [turn("a", true), {"do": "wait", "seconds": 5}, turn("a", false)],
            "else": [turn("b", true)]});
        let actions = json!([nested, turn("fin", true)]);
        scene.add(1, on_press(json!({"type": "single"}), json!([]), actions));
        assert_eq!(commands(&scene.press()), [("b", true), ("fin", true)]);
        scene.state("x", State::Power(true));
        assert_eq!(commands(&scene.press()), [("a", true)]);
        // Le choix est fait : un changement pendant l'attente n'y touche pas.
        scene.state("x", State::Power(false));
        assert_eq!(commands(&scene.wait(5)), [("a", false), ("fin", true)]);
        assert_eq!(scene.engine.next_wake(), None);
    }

    /// Trois appuis, à une seconde d'écart, sur une lampe allumée 10 secondes.
    fn three_presses(mode: Value) -> (Vec<Effect>, Vec<(u64, bool)>) {
        let mut scene = Stage::default();
        let actions = json!([turn("a", true), {"do": "wait", "seconds": 10}, turn("a", false)]);
        scene.add(1, on_press(mode, json!([]), actions));
        let (mut effects, mut log) = (Vec::new(), Vec::new());
        for second in 0..40 {
            if second < 3 {
                effects.extend(scene.press());
            }
            effects.extend(scene.wait(0));
            let done = commands(&effects).len();
            log.extend(commands(&effects)[log.len()..done].iter().map(|&(_, on)| (second, on)));
            effects.extend(scene.wait(1));
            let done = commands(&effects).len();
            log.extend(commands(&effects)[log.len()..done].iter().map(|&(_, on)| (second + 1, on)));
        }
        effects.retain(|effect| matches!(effect, Effect::Skipped(..)));
        (effects, log)
    }

    #[test]
    fn the_mode_decides_what_a_second_trigger_does() {
        let busy = Effect::Skipped(AutomationId(1), Skip::Busy);
        let (skipped, log) = three_presses(json!({"type": "single"}));
        assert_eq!(log, [(0, true), (10, false)]);
        assert_eq!(skipped, [busy.clone(), busy.clone()]);
        let (skipped, log) = three_presses(json!({"type": "restart"}));
        assert_eq!(log, [(0, true), (1, true), (2, true), (12, false)]);
        assert!(skipped.is_empty());
        let (skipped, log) = three_presses(json!({"type": "parallel", "max": 2}));
        assert_eq!(log, [(0, true), (1, true), (10, false), (11, false)]);
        assert_eq!(skipped, std::slice::from_ref(&busy));
        let (skipped, log) = three_presses(json!({"type": "queued", "max": 2}));
        assert_eq!(log, [(0, true), (10, false), (10, true), (20, false)]);
        assert_eq!(skipped, [busy]);
    }

    #[test]
    fn a_change_stops_what_was_running() {
        let actions = |last| json!([{"do": "wait", "seconds": 10}, turn("a", last)]);
        let automation = |last| on_press(json!({"type": "single"}), json!([]), actions(last));
        let mut scene = Stage::default();
        scene.add(1, automation(true));
        scene.press();
        scene.add(1, automation(true));
        assert_eq!(commands(&scene.wait(10)), [("a", true)], "rien n'a changé");
        scene.press();
        scene.add(1, automation(false));
        assert!(scene.wait(20).is_empty());
        scene.press();
        scene.engine.remove(AutomationId(1));
        assert!(scene.wait(20).is_empty());
        let mut disabled = automation(true);
        disabled["enabled"] = false.into();
        scene.add(1, disabled);
        assert!(scene.press().is_empty());
    }

    #[test]
    fn a_loop_is_stopped_then_allowed_again() {
        let mut scene = Stage::default();
        scene.add(1, on_press(json!({"type": "single"}), json!([]), json!([turn("a", true)])));
        let effects: Vec<_> = (0..500).flat_map(|_| scene.press()).collect();
        assert_eq!(commands(&effects).len(), BURST);
        let skipped = effects.iter().filter(|effect| matches!(effect, Effect::Skipped(..)));
        assert_eq!(skipped.collect::<Vec<_>>(), [&Effect::Skipped(AutomationId(1), Skip::TooOften)]);
        scene.wait(10);
        assert_eq!(commands(&scene.press()).len(), 1);
    }

    fn scheduled(trigger: Value, conditions: Value) -> Value {
        json!({"name": "Essai", "triggers": [trigger], "conditions": conditions, "actions": [turn("a", true)]})
    }

    const HOUR: u64 = 3600;

    #[test]
    fn a_schedule_runs_every_day() {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.add(1, scheduled(json!({"on": "time", "at": "07:30"}), json!([])));
        assert!(scene.wait(HOUR + 1799).is_empty());
        assert_eq!(commands(&scene.wait(2)), [("a", true)]);
        assert_eq!(commands(&scene.wait(72 * HOUR)).len(), 3);
    }

    #[test]
    fn a_clock_jump_does_not_run_the_past() {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.add(1, scheduled(json!({"on": "time", "at": "07:30"}), json!([])));
        // La machine a dormi quatre heures.
        scene.clock_s += 4 * 3600;
        assert!(scene.wait(HOUR).is_empty());
        assert_eq!(commands(&scene.wait(24 * HOUR)).len(), 1);
        // Un Raspberry Pi démarre avec une vieille date, puis trouve la bonne.
        let mut scene = Stage::at("1970-01-01T00:00:00Z");
        scene.add(1, scheduled(json!({"on": "time", "at": "07:30"}), json!([])));
        scene.clock_s = "2026-01-05T07:28:00Z".parse::<Timestamp>().unwrap().as_second();
        assert_eq!(commands(&scene.wait(180)).len(), 1);
    }

    #[test]
    fn the_sun_needs_a_place() {
        let mut scene = Stage::at("2026-06-21T12:00:00Z");
        let night = json!([{"if": "sun", "up": false}]);
        scene.add(1, scheduled(json!({"on": "sun", "event": "sunset", "offset_min": 10}), night));
        assert!(scene.wait(24 * HOUR).is_empty());
        let paris = json!({"latitude": 48.8566, "longitude": 2.3522, "time_zone": "Europe/Paris"});
        let paris: crate::Place = serde_json::from_value(paris).unwrap();
        scene.engine.set_calendar(Calendar::from(&paris), scene.now());
        assert_eq!(commands(&scene.wait(48 * HOUR)).len(), 2);
    }

    #[test]
    fn the_last_person_leaving_is_noticed() {
        let mut scene = Stage::default();
        scene.house.occupied = Some(true);
        scene.add(1, scheduled(json!({"on": "presence", "home": false, "held_s": 60}), json!([])));
        let someone = json!([{"if": "presence", "home": true}]);
        scene.add(2, on_press(json!({"type": "single"}), someone, json!([turn("b", true)])));
        assert!(scene.people(true).is_empty());
        assert!(scene.people(false).is_empty());
        assert!(scene.press().is_empty());
        scene.wait(30);
        scene.people(true);
        assert_eq!(commands(&scene.press()), [("b", true)]);
        assert!(scene.wait(60).is_empty());
        scene.people(false);
        assert_eq!(commands(&scene.wait(60)), [("a", true)]);
    }

    #[test]
    fn a_scene_sends_all_its_commands() {
        let mut scene = Stage::default();
        scene.add(1, on_press(json!({"type": "single"}), json!([]), json!([{"do": "scene", "scene": 7}])));
        assert_eq!(scene.press().last(), Some(&Effect::MissingScene(AutomationId(1), SceneId(7))));
        let set = |device: &str, on: bool| json!({"device": device, "command": "set_power", "value": on});
        let film = json!({"name": "Film", "commands": [set("a", false), set("b", true)]});
        scene.house.scenes.insert(SceneId(7), serde_json::from_value(film).unwrap());
        assert_eq!(commands(&scene.press()), [("a", false), ("b", true)]);
    }

    /// Redémarre après `seconds` d'arrêt, avec les mêmes automatisations.
    fn restart(before: Stage, seconds: i64, automation: Value) -> Stage {
        let saved = serde_json::to_string(&before.engine.pending()).unwrap();
        let mut after = Stage { clock_s: before.now().wall.as_second() + seconds, ..Stage::default() };
        after.add(1, automation);
        let now = after.now();
        for (id, pending) in serde_json::from_str::<BTreeMap<AutomationId, Pending>>(&saved).unwrap() {
            after.engine.restore(id, pending, now);
        }
        after
    }

    fn timer(mode: Value) -> Value {
        let actions = json!([turn("a", true), {"do": "wait", "seconds": 120}, turn("a", false), turn("b", true)]);
        on_press(mode, json!([]), actions)
    }

    fn pressed() -> Stage {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.add(1, timer(json!({"type": "single"})));
        scene.press();
        scene.wait(20);
        scene
    }

    #[test]
    fn a_wait_continues_after_a_restart() {
        let single = || timer(json!({"type": "single"}));
        let mut scene = restart(pressed(), 30, single());
        scene.engine.ready(scene.now());
        assert_eq!(scene.press(), [Effect::Skipped(AutomationId(1), Skip::Busy)]);
        assert!(scene.wait(69).is_empty());
        assert_eq!(commands(&scene.wait(1)), [("a", false), ("b", true)]);
        assert!(scene.engine.pending().is_empty());

        // Finie pendant l'arrêt : elle attend seulement les appareils.
        let mut scene = restart(pressed(), 3600, single());
        assert!(scene.wait(60).is_empty());
        scene.engine.ready(scene.now());
        assert!(scene.wait(9).is_empty());
        assert_eq!(commands(&scene.wait(1)).len(), 2);

        // Un réseau qui ne revient pas ne bloque pas le reste pour toujours.
        let mut scene = restart(pressed(), 3600, single());
        assert_eq!(commands(&scene.wait(300)).len(), 2);

        let mut scene = restart(pressed(), 25 * 3600, single());
        assert!(scene.wait(600).is_empty(), "trop ancienne");
        assert_eq!(commands(&scene.press()), [("a", true)]);
    }

    #[test]
    fn a_wrong_clock_does_not_stretch_a_wait() {
        let mut scene = restart(pressed(), -30 * 24 * 3600, timer(json!({"type": "single"})));
        scene.engine.ready(scene.now());
        // L'heure exacte arrive ensuite, et ne change rien à la durée.
        scene.clock_s += 30 * 24 * 3600;
        scene.engine.tick(scene.now(), &scene.house);
        let until = scene.engine.pending()[&AutomationId(1)].runs[0].until;
        assert_eq!(until.duration_since(scene.now().wall).as_secs(), 120);
        assert!(scene.wait(119).is_empty());
        assert_eq!(commands(&scene.wait(1)).len(), 2);
    }

    #[test]
    fn a_queue_survives_and_a_changed_step_does_not() {
        let queued = json!({"type": "queued", "max": 3});
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.add(1, timer(queued.clone()));
        for _ in 0..3 {
            scene.press();
        }
        let mut scene = restart(scene, 0, timer(queued));
        assert_eq!(commands(&scene.wait(3600)).iter().filter(|(device, _)| *device == "b").count(), 3);

        let other = on_press(json!({"type": "single"}), json!([]), json!([turn("a", true), turn("b", true)]));
        let mut scene = restart(pressed(), 0, other);
        assert!(scene.wait(3600).is_empty());
    }

    #[test]
    fn a_held_state_continues_unless_it_changed() {
        let held = || {
            let mut scene = Stage::at("2026-01-05T06:00:00Z");
            scene.state("presence", State::Occupancy(false));
            scene.add(1, on_motion(json!(60)));
            scene.state("presence", State::Occupancy(true));
            restart(scene, 5, on_motion(json!(60)))
        };
        let mut scene = held();
        scene.engine.ready(scene.now());
        scene.state("presence", State::Occupancy(true));
        assert!(scene.wait(54).is_empty());
        assert_eq!(commands(&scene.wait(1)), [("lampe", true)]);
        let mut scene = held();
        scene.engine.ready(scene.now());
        scene.state("presence", State::Occupancy(false));
        assert!(scene.wait(600).is_empty());
    }

    fn traces(scene: &Stage) -> Vec<Trace> {
        scene.engine.traces(AutomationId(1)).unwrap().cloned().collect()
    }

    #[test]
    fn a_trace_explains_what_happened() {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.state("frigo", State::Power(false));
        scene.state("porte", State::Contact(true));
        let any = json!({"if": "any", "conditions": [is("frigo", "power", true), is("absent", "power", true)]});
        let open = is("porte", "contact", true);
        let choice = json!({"do": "if", "condition": open, "then": [turn("a", true)], "else": [turn("b", true)]});
        let wait = json!({"do": "wait", "seconds": 60});
        scene.add(1, on_press(json!({"type": "single"}), json!([any]), json!([choice, wait, turn("c", true)])));

        scene.press();
        let blocked = &traces(&scene)[0];
        assert_eq!((blocked.outcome, blocked.trigger), (Outcome::Blocked, Some(0)));
        let held: Vec<_> = blocked.conditions.iter().map(|verdict| verdict.held).collect();
        assert_eq!(held, [None, Some(false), None]);
        assert_eq!(blocked.conditions[1].value, Some(State::Power(false)));

        scene.state("frigo", State::Power(true));
        let effects = scene.press();
        scene.press();
        let [_, running, busy] = &traces(&scene)[..] else { panic!() };
        assert_eq!((running.outcome, busy.outcome), (Outcome::Running, Outcome::Busy));
        // Le « si » est l'action 0, son contenu 1 et 2, l'attente 3.
        let steps = |trace: &Trace| trace.steps.iter().map(|done| done.action).collect::<Vec<_>>();
        assert_eq!(steps(running), [0, 1, 3]);
        assert_eq!(running.steps[0].conditions.len(), 1);
        assert_eq!(running.steps[2].until_ms, Some(running.at_ms + 60_000));

        let origin = effects.iter().find_map(|effect| match effect {
            Effect::Command { origin, .. } => Some(*origin),
            _ => None,
        });
        scene.engine.failed(AutomationId(1), origin.unwrap(), id("a"), "pas de réponse".into());
        scene.wait(60);
        let finished = &traces(&scene)[1];
        assert_eq!((finished.outcome, steps(finished)), (Outcome::Finished, vec![0, 1, 3, 4]));
        assert_eq!(finished.steps[1].problems[0].reason, "pas de réponse");
    }

    #[test]
    fn blocked_attempts_do_not_hide_the_real_ones() {
        let mut scene = Stage::default();
        scene.state("frigo", State::Power(true));
        scene
            .add(1, on_press(json!({"type": "single"}), json!([is("frigo", "power", true)]), json!([turn("a", true)])));
        scene.press();
        scene.state("frigo", State::Power(false));
        (0..50).for_each(|_| drop(scene.press()));
        let kept = traces(&scene);
        assert_eq!((kept.len(), kept[0].outcome), (21, Outcome::Finished));
    }

    #[test]
    fn traces_follow_the_mode_and_the_changes() {
        let restarting = timer(json!({"type": "restart"}));
        let mut scene = Stage::default();
        scene.add(1, restarting.clone());
        scene.press();
        scene.press();
        let outcomes = |scene: &Stage| traces(scene).iter().map(|trace| trace.outcome).collect::<Vec<_>>();
        assert_eq!(outcomes(&scene), [Outcome::Interrupted, Outcome::Running]);
        // Suspendre garde les traces, changer la phrase les efface.
        let mut paused = restarting;
        paused["enabled"] = json!(false);
        scene.add(1, paused);
        assert_eq!(outcomes(&scene), [Outcome::Interrupted, Outcome::Interrupted]);
        scene.add(1, on_motion(Value::Null));
        assert!(outcomes(&scene).is_empty());

        let queued = timer(json!({"type": "queued", "max": 3}));
        scene.add(1, queued.clone());
        scene.press();
        scene.press();
        assert_eq!(outcomes(&scene), [Outcome::Running, Outcome::Queued]);
        scene.wait(120);
        assert_eq!(outcomes(&scene), [Outcome::Finished, Outcome::Running]);
        scene.press();
        let mut scene = restart(scene, 0, queued);
        scene.wait(3600);
        let resumed = traces(&scene);
        assert_eq!(outcomes(&scene), [Outcome::Finished, Outcome::Finished]);
        assert!(resumed.iter().all(|trace| trace.trigger.is_none()));
    }

    fn play(scene: &Stage, automation: &Value, more: Value) -> Result<Trace, Unplayable> {
        let mut trial = json!({"automation": automation, "trigger": 0});
        trial.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let trial: Trial = serde_json::from_value(trial).unwrap();
        let refusal = |device: &DeviceId, _: Command| (device.as_str() == "absent").then(|| "absent".to_owned());
        scene.engine.play(trial, scene.now().wall, &scene.house, refusal)
    }

    fn done(trace: &Trace) -> Vec<(usize, i64)> {
        trace.steps.iter().map(|done| (done.action, (done.at_ms - trace.at_ms) / 1000)).collect()
    }

    #[test]
    fn a_trial_plays_everything_and_changes_nothing() {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        scene.state("lampe", State::Power(false));
        let choice = json!({"do": "if", "condition": is("lampe", "power", true), "then": [turn("absent", true)]});
        let wait = json!({"do": "wait", "seconds": 7200});
        let actions = json!([turn("lampe", true), choice, wait, choice, wait]);
        let automation = on_press(json!({"type": "restart"}), json!([]), actions);
        let trace = play(&scene, &automation, json!({})).unwrap();
        // L'ordre n'est suivi d'effet qu'après l'attente, comme en vrai.
        assert_eq!(done(&trace), [(0, 0), (1, 0), (3, 0), (4, 7200), (5, 7200), (6, 7200)]);
        assert_eq!((trace.outcome, trace.steps[4].problems.len()), (Outcome::Finished, 1));
        assert_eq!(scene.house.state(&id("lampe"), Capability::Power), Some(State::Power(false)));
        assert!(scene.engine.automations().next().is_none());
    }

    #[test]
    fn a_trial_sets_the_cause_and_the_time() {
        let mut scene = Stage::at("2026-01-05T06:00:00Z");
        let place = json!({"latitude": 48.8566, "longitude": 2.3522, "time_zone": "Europe/Paris"});
        scene.engine.set_calendar(Calendar::from(&serde_json::from_value::<crate::Place>(place).unwrap()), scene.now());
        let test = json!({"comparison": "above", "capability": "temperature", "value": 250});
        let mut automation = on_motion(Value::Null);
        automation["triggers"] = json!([{"on": "state", "device": "climat", "test": test}]);
        automation["conditions"] = json!([{"if": "time", "after": "22:00", "before": "23:00"}]);
        assert_eq!(play(&scene, &automation, json!({})).unwrap().outcome, Outcome::Blocked);
        let forced = play(&scene, &automation, json!({"forced": true})).unwrap();
        assert_eq!((forced.outcome, forced.conditions[0].held), (Outcome::Finished, Some(false)));
        let evening = play(&scene, &automation, json!({"time": "22:30"})).unwrap();
        assert_eq!(evening.outcome, Outcome::Finished);
        assert_eq!(evening.at_ms, "2026-01-05T21:30:00Z".parse::<Timestamp>().unwrap().as_millisecond());
        assert_eq!(play(&scene, &automation, json!({"trigger": 4})), Err(Unplayable::NoTrigger));

        automation["triggers"] = json!([{"on": "sun", "event": "sunset"}]);
        scene.engine.set_calendar(Calendar::system(), scene.now());
        assert_eq!(play(&scene, &automation, json!({})), Err(Unplayable::NoPassage));
    }
}
