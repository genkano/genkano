use std::collections::{BTreeMap, VecDeque};

use rusty_home_model::{Capability, Command, DeviceId, Event, EventKind, State};
use serde::{Deserialize, Serialize};

use crate::definition::{Action, Automation, Condition, Mode, Trigger};

/// Au-delà de `BURST` lancements en `BURST_MS`, deux automatisations se
/// répondent sans fin.
const BURST: usize = 100;
const BURST_MS: u64 = 10_000;

/// Identifie une automatisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AutomationId(pub i64);

/// Ce que le moteur consulte dans la maison.
pub trait House {
    /// La dernière valeur connue, même si l'appareil est muet.
    fn state(&self, device: &DeviceId, capability: Capability) -> Option<State>;
    /// L'appareil est joignable, ou `None` s'il est inconnu.
    fn available(&self, device: &DeviceId) -> Option<bool>;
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
    /// Une commande est à envoyer.
    Command {
        /// L'automatisation qui la demande.
        automation: AutomationId,
        /// L'appareil visé.
        device: DeviceId,
        /// L'ordre donné.
        command: Command,
    },
}

/// Une étape, une fois les « si » mis à plat. Une exécution se résume ainsi à
/// un numéro d'étape.
enum Step {
    Command(DeviceId, Command),
    Wait(u64),
    /// Saute à cette étape si la condition n'est pas vraie.
    Unless(Condition, usize),
    Jump(usize),
}

fn flatten(actions: &[Action], steps: &mut Vec<Step>) {
    for action in actions {
        match action {
            Action::Command { device, command } => steps.push(Step::Command(device.clone(), *command)),
            Action::Wait { seconds } => steps.push(Step::Wait(seconds.as_ms())),
            Action::If { condition, then, otherwise } => {
                let test = steps.len();
                steps.push(Step::Jump(0));
                flatten(then, steps);
                let end = steps.len();
                steps.push(Step::Jump(0));
                steps[test] = Step::Unless(condition.clone(), steps.len());
                flatten(otherwise, steps);
                steps[end] = Step::Jump(steps.len());
            }
        }
    }
}

/// `None` si une valeur nécessaire est inconnue.
fn holds(condition: &Condition, house: &impl House) -> Option<bool> {
    match condition {
        Condition::State { device, test } => {
            let value = house.state(device, test.state().capability())?;
            house.available(device)?.then(|| test.passes(value))
        }
        Condition::All { conditions } => decide(conditions, house, false),
        Condition::Any { conditions } => decide(conditions, house, true),
        Condition::Not { condition } => holds(condition, house).map(|held| !held),
    }
}

/// Une seule condition égale à `decisive` suffit à trancher.
fn decide(conditions: &[Condition], house: &impl House, decisive: bool) -> Option<bool> {
    let mut result = Some(!decisive);
    for condition in conditions {
        match holds(condition, house) {
            Some(held) if held == decisive => return Some(decisive),
            Some(_) => {}
            None => result = None,
        }
    }
    result
}

/// Le suivi d'un déclencheur.
#[derive(Default)]
struct Watch {
    /// Le dernier résultat du test, ou `None` avant la première valeur.
    met: Option<bool>,
    /// Le moment où le test aura été vrai assez longtemps.
    due: Option<u64>,
}

impl Watch {
    fn new(trigger: &Trigger, house: &impl House) -> Self {
        let met = match trigger {
            Trigger::State { device, test, .. } => {
                house.state(device, test.state().capability()).map(|value| test.passes(value))
            }
            Trigger::Availability { device, available, .. } => house.available(device).map(|now| now == *available),
            Trigger::Action { .. } => None,
        };
        Self { met, due: None }
    }

    /// Indique si le déclencheur se lance maintenant.
    fn observe(&mut self, trigger: &Trigger, event: &Event, now_ms: u64) -> bool {
        let (met, held) = match (trigger, &event.kind) {
            (Trigger::Action { device, action }, EventKind::ActionTriggered(done)) => {
                return *device == event.device && action == done;
            }
            (Trigger::State { device, test, held_s }, EventKind::StateChanged(state))
                if *device == event.device && test.state().capability() == state.capability() =>
            {
                (test.passes(*state), held_s)
            }
            (Trigger::Availability { device, available, held_s }, EventKind::AvailabilityChanged(now))
                if *device == event.device =>
            {
                (now == available, held_s)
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
        self.due = held.map(|held| now_ms + held.as_ms());
        self.due.is_none()
    }
}

/// Une exécution en attente.
struct Run {
    step: usize,
    wake: u64,
}

struct Loaded {
    automation: Automation,
    steps: Vec<Step>,
    watches: Vec<Watch>,
    runs: Vec<Run>,
    /// Déclenchements gardés pour plus tard, en mode `Queued`.
    waiting: usize,
    /// Les derniers lancements.
    starts: VecDeque<u64>,
    /// L'excès de lancements est déjà annoncé.
    overrun: bool,
}

impl Loaded {
    fn new(automation: Automation, house: &impl House) -> Self {
        let mut steps = Vec::new();
        flatten(&automation.actions, &mut steps);
        let watches = automation.triggers.iter().map(|trigger| Watch::new(trigger, house)).collect();
        Self { automation, steps, watches, runs: Vec::new(), waiting: 0, starts: VecDeque::new(), overrun: false }
    }

    fn trigger(&mut self, id: AutomationId, now_ms: u64, house: &impl House, out: &mut Vec<Effect>) {
        if decide(&self.automation.conditions, house, false) != Some(true) {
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
                    return;
                }
                false
            }
            Mode::Queued { .. } => true,
        };
        if allowed {
            self.start(id, now_ms, house, out);
        } else {
            out.push(Effect::Skipped(id, Skip::Busy));
        }
    }

    fn start(&mut self, id: AutomationId, now_ms: u64, house: &impl House, out: &mut Vec<Effect>) {
        while self.starts.front().is_some_and(|&start| start + BURST_MS <= now_ms) {
            self.starts.pop_front();
        }
        if self.starts.len() >= BURST {
            if !self.overrun {
                out.push(Effect::Skipped(id, Skip::TooOften));
            }
            self.overrun = true;
            return;
        }
        self.overrun = false;
        self.starts.push_back(now_ms);
        if self.automation.mode == Mode::Restart {
            self.runs.clear();
        }
        out.push(Effect::Started(id));
        self.advance(id, 0, now_ms, house, out);
    }

    /// Suit les étapes jusqu'à la prochaine attente ou la fin.
    fn advance(&mut self, id: AutomationId, mut step: usize, now_ms: u64, house: &impl House, out: &mut Vec<Effect>) {
        while let Some(current) = self.steps.get(step) {
            step += 1;
            match current {
                Step::Command(device, command) => {
                    out.push(Effect::Command { automation: id, device: device.clone(), command: *command });
                }
                Step::Wait(duration) => {
                    self.runs.push(Run { step, wake: now_ms + duration });
                    return;
                }
                Step::Unless(condition, target) => {
                    if holds(condition, house) != Some(true) {
                        step = *target;
                    }
                }
                Step::Jump(target) => step = *target,
            }
        }
    }

    fn tick(&mut self, id: AutomationId, now_ms: u64, house: &impl House, out: &mut Vec<Effect>) {
        for index in 0..self.watches.len() {
            if self.watches[index].due.take_if(|due| *due <= now_ms).is_some() {
                self.trigger(id, now_ms, house, out);
            }
        }
        // La plus ancienne d'abord. Une exécution qui continue attend au moins
        // une seconde de plus : la boucle se termine.
        while let Some(index) = self.runs.iter().position(|run| run.wake <= now_ms) {
            let run = self.runs.remove(index);
            self.advance(id, run.step, now_ms, house, out);
        }
        while self.waiting > 0 && self.runs.is_empty() {
            self.waiting -= 1;
            self.start(id, now_ms, house, out);
        }
    }

    fn next_wake(&self) -> Option<u64> {
        let dues = self.watches.iter().filter_map(|watch| watch.due);
        dues.chain(self.runs.iter().map(|run| run.wake)).min()
    }
}

/// Le moteur et ses exécutions en cours.
///
/// Les heures sont en millisecondes, depuis une origine quelconque qui ne
/// recule jamais.
#[derive(Default)]
pub struct Engine(BTreeMap<AutomationId, Loaded>);

impl Engine {
    /// Ajoute ou remplace une automatisation. Ses exécutions en cours
    /// s'arrêtent, sauf si rien n'a changé.
    pub fn set(&mut self, id: AutomationId, automation: Automation, house: &impl House) {
        if self.0.get(&id).is_none_or(|known| known.automation != automation) {
            self.0.insert(id, Loaded::new(automation, house));
        }
    }

    /// Retire une automatisation et arrête ses exécutions.
    pub fn remove(&mut self, id: AutomationId) {
        self.0.remove(&id);
    }

    /// Les automatisations, triées par identifiant.
    pub fn automations(&self) -> impl Iterator<Item = (AutomationId, &Automation)> {
        self.0.iter().map(|(&id, loaded)| (id, &loaded.automation))
    }

    /// Suit un changement que `house` contient déjà.
    pub fn event(&mut self, event: &Event, now_ms: u64, house: &impl House) -> Vec<Effect> {
        let mut out = Vec::new();
        for (&id, loaded) in self.enabled() {
            let mut triggered = false;
            for (watch, trigger) in loaded.watches.iter_mut().zip(&loaded.automation.triggers) {
                triggered |= watch.observe(trigger, event, now_ms);
            }
            // Un même changement ne lance qu'une exécution.
            if triggered {
                loaded.trigger(id, now_ms, house, &mut out);
            }
        }
        out
    }

    /// Reprend ce qui devait se passer avant `now_ms`.
    pub fn tick(&mut self, now_ms: u64, house: &impl House) -> Vec<Effect> {
        let mut out = Vec::new();
        for (&id, loaded) in self.enabled() {
            loaded.tick(id, now_ms, house, &mut out);
        }
        out
    }

    /// Le moment du prochain [`Engine::tick`] utile.
    pub fn next_wake(&self) -> Option<u64> {
        self.0.values().filter_map(Loaded::next_wake).min()
    }

    fn enabled(&mut self) -> impl Iterator<Item = (&AutomationId, &mut Loaded)> {
        self.0.iter_mut().filter(|(_, loaded)| loaded.automation.enabled)
    }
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
    }

    impl House for Rooms {
        fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
            self.states.get(device)?.get(capability)
        }

        fn available(&self, device: &DeviceId) -> Option<bool> {
            self.states.contains_key(device).then(|| !self.silent.contains(device))
        }
    }

    /// Une maison, un moteur et une horloge que l'essai avance.
    #[derive(Default)]
    struct Scene {
        house: Rooms,
        engine: Engine,
        now_ms: u64,
    }

    impl Scene {
        fn add(&mut self, id: i64, automation: Value) {
            self.engine.set(AutomationId(id), serde_json::from_value(automation).unwrap(), &self.house);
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
            self.engine.event(&Event { at_ms: 0, device, kind }, self.now_ms, &self.house)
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
                out.extend(self.engine.tick(wake, &self.house));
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
        let mut scene = Scene::default();
        scene.add(1, on_motion(Value::Null));
        assert!(scene.state("presence", State::Occupancy(true)).is_empty(), "la première valeur ne compte pas");
        assert!(scene.state("presence", State::Occupancy(false)).is_empty());
        assert_eq!(commands(&scene.state("presence", State::Occupancy(true))), [("lampe", true)]);
        assert!(scene.state("presence", State::Occupancy(true)).is_empty());
        assert!(scene.state("autre", State::Occupancy(true)).is_empty());
    }

    #[test]
    fn a_new_automation_knows_the_current_state() {
        let mut scene = Scene::default();
        scene.state("presence", State::Occupancy(false));
        scene.add(1, on_motion(Value::Null));
        assert_eq!(commands(&scene.state("presence", State::Occupancy(true))), [("lampe", true)]);
    }

    #[test]
    fn a_threshold_triggers_once_per_crossing() {
        let warm = |tenths| State::Temperature(Celsius::new(tenths).unwrap());
        let mut scene = Scene::default();
        let test = json!({"comparison": "above", "capability": "temperature", "value": 250});
        let trigger = json!({"on": "state", "device": "climat", "test": test});
        scene.add(1, json!({"name": "Chaud", "triggers": [trigger], "actions": [turn("ventilateur", true)]}));
        let started: Vec<_> =
            [240, 250, 251, 260, 249, 255].map(|tenths| scene.state("climat", warm(tenths)).len()).into();
        assert_eq!(started, [0, 0, 2, 0, 0, 2]);
    }

    #[test]
    fn a_held_state_waits_without_interruption() {
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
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
        let mut scene = Scene::default();
        scene.add(1, on_press(json!({"type": "single"}), json!([]), json!([turn("a", true)])));
        let effects: Vec<_> = (0..500).flat_map(|_| scene.press()).collect();
        assert_eq!(commands(&effects).len(), BURST);
        let skipped = effects.iter().filter(|effect| matches!(effect, Effect::Skipped(..)));
        assert_eq!(skipped.collect::<Vec<_>>(), [&Effect::Skipped(AutomationId(1), Skip::TooOften)]);
        scene.wait(10);
        assert_eq!(commands(&scene.press()).len(), 1);
    }
}
