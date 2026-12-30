//! Le moteur et sa propre image de la maison, qu'il tient à jour avec ce qu'on
//! lui raconte. Il peut ainsi vivre loin d'elle, dans une extension.

use std::collections::{BTreeMap, BTreeSet};

use rusty_home_model::{Capability, Command, Device, DeviceId, DeviceStates, Event, EventKind, State};
use serde::{Deserialize, Serialize};

use crate::{
    Automation, AutomationId, Calendar, Effect, Engine, House, Now, Origin, Pending, Place, Scene, SceneId, Skip,
    Trace, Trial, Unplayable,
};

/// Un appareil et ce qu'on en sait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// L'appareil lui-même.
    pub device: Device,
    /// Ses dernières valeurs connues, même s'il est muet.
    pub states: Vec<State>,
    /// Il est joignable.
    pub available: bool,
}

/// Toute la maison, telle que le moteur la découvre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surroundings {
    /// Le fuseau horaire à suivre tant que `place` manque.
    pub zone: String,
    /// L'endroit de la maison, s'il est réglé.
    pub place: Option<Place>,
    /// Quelqu'un est à la maison, ou `None` si personne ne le dit.
    pub occupied: Option<bool>,
    /// Les appareils sont revenus : les attentes gardées peuvent continuer.
    pub ready: bool,
    /// Tous les appareils.
    pub devices: Vec<Known>,
    /// Toutes les scènes.
    pub scenes: BTreeMap<SceneId, Scene>,
    /// Toutes les automatisations.
    pub automations: BTreeMap<AutomationId, Automation>,
    /// Ce qu'elles avaient en cours.
    pub pending: BTreeMap<AutomationId, Pending>,
}

/// Ce que la maison raconte au moteur, dans l'ordre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum News {
    /// Toute la maison : au départ, ou parce que des nouvelles se sont perdues.
    Home(Box<Surroundings>),
    /// La nouvelle liste des appareils.
    Devices(Vec<Known>),
    /// Un appareil a changé, ou un bouton a été touché.
    Event(Event),
    /// Quelqu'un est à la maison, ou il n'y a plus personne.
    Presence(Option<bool>),
    /// Le nouvel endroit de la maison.
    Place(Place),
    /// Une automatisation est nouvelle, a changé, ou n'existe plus.
    Automation {
        /// Son numéro.
        id: AutomationId,
        /// Sa définition, ou `None` si elle est effacée.
        automation: Option<Box<Automation>>,
    },
    /// Une scène est nouvelle, a changé, ou n'existe plus.
    Scene {
        /// Son numéro.
        id: SceneId,
        /// Sa définition, ou `None` si elle est effacée.
        scene: Option<Scene>,
    },
    /// Les appareils sont revenus.
    Ready,
    /// Une commande est restée sans effet.
    Failed {
        /// L'automatisation qui l'a demandée.
        automation: AutomationId,
        /// L'action qui l'a donnée.
        origin: Origin,
        /// L'appareil visé.
        device: DeviceId,
        /// L'explication à montrer.
        reason: String,
    },
    /// Quelqu'un veut lire les traces d'une automatisation.
    Traces {
        /// À rendre avec la réponse.
        ask: u64,
        /// Son numéro.
        id: AutomationId,
    },
    /// Quelqu'un veut essayer une automatisation sans rien envoyer.
    Trial {
        /// À rendre avec la réponse.
        ask: u64,
        /// Ce qu'il faut jouer.
        trial: Box<Trial>,
    },
}

/// Ce que le moteur demande à la maison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wish {
    /// Envoyer une commande.
    Command {
        /// L'automatisation qui la demande.
        automation: AutomationId,
        /// L'action qui la donne, à rendre si elle échoue.
        origin: Origin,
        /// L'appareil visé.
        device: DeviceId,
        /// L'ordre donné.
        command: Command,
    },
    /// Garder ce qui est en cours, à la place du précédent.
    Pending(BTreeMap<AutomationId, Pending>),
    /// Les traces demandées, la plus récente d'abord.
    Traces {
        /// Le numéro de la demande.
        ask: u64,
        /// Vide si l'automatisation n'existe pas.
        traces: Vec<Trace>,
    },
    /// L'histoire d'un essai.
    Played {
        /// Le numéro de la demande.
        ask: u64,
        /// Ce qui se passerait.
        trace: Trace,
    },
    /// L'essai n'est pas possible.
    Unplayable {
        /// Le numéro de la demande.
        ask: u64,
        /// Pourquoi.
        reason: Unplayable,
    },
}

/// Ce que donne le pilote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Une demande à la maison.
    Wish(Wish),
    /// Un avertissement pour le journal.
    Warning(String),
}

/// L'image de la maison.
#[derive(Default)]
struct Mirror {
    devices: BTreeMap<DeviceId, (Device, DeviceStates)>,
    unavailable: BTreeSet<DeviceId>,
    occupied: Option<bool>,
    scenes: BTreeMap<SceneId, Scene>,
}

impl House for Mirror {
    fn state(&self, device: &DeviceId, capability: Capability) -> Option<State> {
        self.devices.get(device)?.1.get(capability)
    }

    fn available(&self, device: &DeviceId) -> Option<bool> {
        self.devices.get(device).map(|_| !self.unavailable.contains(device))
    }

    fn occupied(&self) -> Option<bool> {
        self.occupied
    }

    fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.get(&id)
    }
}

impl Mirror {
    fn furnish(&mut self, all: Vec<Known>) {
        self.unavailable = all.iter().filter(|known| !known.available).map(|known| known.device.id.clone()).collect();
        let devices = all.into_iter().map(|Known { device, states, .. }| {
            let mut kept = DeviceStates::default();
            for state in states {
                kept.set(state);
            }
            (device.id.clone(), (device, kept))
        });
        self.devices = devices.collect();
    }

    fn follow(&mut self, Event { device, kind, .. }: &Event) {
        match kind {
            EventKind::StateChanged(state) => {
                if let Some((_, states)) = self.devices.get_mut(device) {
                    states.set(*state);
                }
            }
            EventKind::AvailabilityChanged(true) => {
                self.unavailable.remove(device);
            }
            EventKind::AvailabilityChanged(false) => {
                self.unavailable.insert(device.clone());
            }
            EventKind::ActionTriggered(_) | EventKind::CommandUpdated { .. } => {}
        }
    }

    /// Pourquoi l'appareil n'exécuterait pas cette commande.
    fn refusal(&self, device: &DeviceId, command: Command) -> Option<String> {
        let Some((known, _)) = self.devices.get(device) else {
            return Some(format!("l'appareil {device} n'existe pas"));
        };
        match known.accepts(command) {
            Err(error) => Some(error.to_string()),
            Ok(()) if self.unavailable.contains(device) => Some("l'appareil ne répond pas en ce moment".into()),
            Ok(()) => None,
        }
    }

    /// Ce qui sépare une ancienne image de celle-ci, comme si chaque changement
    /// venait d'arriver.
    fn since(&self, old: &Self, at_ms: u64) -> Vec<Event> {
        let mut events = Vec::new();
        for (id, (_, states)) in &self.devices {
            let Some((_, before)) = old.devices.get(id) else { continue };
            let mut note = |kind| events.push(Event { at_ms, device: id.clone(), kind });
            if self.available(id) != old.available(id) {
                note(EventKind::AvailabilityChanged(!self.unavailable.contains(id)));
            }
            let changed = states.iter().filter(|state| before.get(state.capability()) != Some(*state));
            changed.for_each(|state| note(EventKind::StateChanged(state)));
        }
        events
    }
}

/// Un moteur qui ne connaît la maison que par ses nouvelles.
#[derive(Default)]
pub struct Pilot {
    engine: Engine,
    mirror: Mirror,
    /// Il a déjà reçu toute la maison une fois.
    settled: bool,
    /// Ce que la maison garde déjà.
    kept: BTreeMap<AutomationId, Pending>,
}

impl Pilot {
    /// Suit une nouvelle de la maison.
    pub fn hear(&mut self, news: News, now: Now) -> Vec<Output> {
        let Self { engine, mirror, .. } = self;
        let mut out = Vec::new();
        let effects = match news {
            News::Home(all) => self.settle(*all, now),
            News::Devices(devices) => {
                mirror.furnish(devices);
                Vec::new()
            }
            News::Event(event) => {
                mirror.follow(&event);
                engine.event(&event, now, mirror)
            }
            News::Presence(occupied) => {
                mirror.occupied = occupied;
                occupied.map(|occupied| engine.presence(occupied, now, mirror)).unwrap_or_default()
            }
            News::Place(place) => {
                engine.set_calendar(Calendar::from(&place), now);
                Vec::new()
            }
            News::Automation { id, automation } => {
                match automation {
                    Some(automation) => engine.set(id, *automation, now, mirror),
                    None => engine.remove(id),
                }
                Vec::new()
            }
            News::Scene { id, scene } => {
                match scene {
                    Some(scene) => mirror.scenes.insert(id, scene),
                    None => mirror.scenes.remove(&id),
                };
                Vec::new()
            }
            News::Ready => {
                engine.ready(now);
                Vec::new()
            }
            News::Failed { automation, origin, device, reason } => {
                engine.failed(automation, origin, device, reason);
                Vec::new()
            }
            News::Traces { ask, id } => {
                let traces = engine.traces(id).map(|traces| traces.rev().cloned().collect()).unwrap_or_default();
                out.push(Output::Wish(Wish::Traces { ask, traces }));
                Vec::new()
            }
            News::Trial { ask, trial } => {
                let played = engine.play(*trial, now.wall, mirror, |device, command| mirror.refusal(device, command));
                out.push(Output::Wish(match played {
                    Ok(trace) => Wish::Played { ask, trace },
                    Err(reason) => Wish::Unplayable { ask, reason },
                }));
                Vec::new()
            }
        };
        self.follow(effects, &mut out);
        out
    }

    /// Reprend ce qui devait se passer avant `now`.
    pub fn tick(&mut self, now: Now) -> Vec<Output> {
        let effects = self.engine.tick(now, &self.mirror);
        let mut out = Vec::new();
        self.follow(effects, &mut out);
        out
    }

    /// Le moment du prochain [`Pilot::tick`] utile, dans l'unité de [`Now::ms`].
    pub fn next_wake(&self) -> Option<u64> {
        self.engine.next_wake()
    }

    fn settle(&mut self, all: Surroundings, now: Now) -> Vec<Effect> {
        let Surroundings { zone, place, occupied, ready, devices, scenes, automations, pending } = all;
        let mut mirror = Mirror { occupied, scenes, ..Mirror::default() };
        mirror.furnish(devices);
        let old = std::mem::replace(&mut self.mirror, mirror);
        let Self { engine, mirror, .. } = self;
        engine.set_calendar(place.as_ref().map_or_else(|| Calendar::zone(&zone), Calendar::from), now);
        let gone: Vec<_> = engine.automations().map(|(id, _)| id).filter(|id| !automations.contains_key(id)).collect();
        gone.into_iter().for_each(|id| engine.remove(id));
        for (id, automation) in automations {
            engine.set(id, automation, now, mirror);
        }
        self.kept.clone_from(&pending);
        let mut effects = Vec::new();
        if std::mem::replace(&mut self.settled, true) {
            // Des nouvelles se sont perdues : seul leur résultat est connu.
            let at_ms = u64::try_from(now.wall.as_millisecond()).unwrap_or_default();
            for event in mirror.since(&old, at_ms) {
                effects.extend(engine.event(&event, now, mirror));
            }
            if let Some(occupied) = mirror.occupied.filter(|_| mirror.occupied != old.occupied) {
                effects.extend(engine.presence(occupied, now, mirror));
            }
        } else {
            for (id, pending) in pending {
                engine.restore(id, pending, now);
            }
        }
        if ready {
            engine.ready(now);
        }
        effects
    }

    fn follow(&mut self, effects: Vec<Effect>, out: &mut Vec<Output>) {
        out.extend(effects.into_iter().filter_map(|effect| {
            Some(match effect {
                Effect::Started(_) | Effect::Skipped(_, Skip::Busy) => return None,
                Effect::Skipped(id, Skip::TooOften) => {
                    Output::Warning(format!("automatisation {} lancée trop souvent, suspendue quelques secondes", id.0))
                }
                Effect::MissingScene(id, scene) => {
                    Output::Warning(format!("automatisation {} : la scène {} est introuvable", id.0, scene.0))
                }
                Effect::Command { automation, origin, device, command } => {
                    Output::Wish(Wish::Command { automation, origin, device, command })
                }
            })
        }));
        let pending = self.engine.pending();
        if self.kept != pending {
            out.push(Output::Wish(Wish::Pending(pending.clone())));
            self.kept = pending;
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(ms: u64) -> Now {
        let start = "2026-01-05T06:00:00Z".parse::<jiff::Timestamp>().unwrap();
        Now { ms, wall: start + jiff::SignedDuration::from_millis(ms.try_into().unwrap()) }
    }

    fn surroundings(lit: bool) -> Surroundings {
        let lamp = |id: &str, on: bool| {
            json!({
                "device": {"id": id, "name": id, "placement": null, "capabilities": ["power"]},
                "states": [{"capability": "power", "value": on}],
                "available": true
            })
        };
        let is_on = json!({"comparison": "equal", "capability": "power", "value": true});
        let order = |on| json!({"do": "command", "device": "suiveuse", "command": "set_power", "value": on});
        serde_json::from_value(json!({
            "zone": "Europe/Paris",
            "place": null,
            "occupied": true,
            "ready": true,
            "devices": [lamp("meneuse", lit), lamp("suiveuse", false)],
            "scenes": {"4": {"name": "Rien", "commands": [order(false)]}},
            "automations": {"7": {
                "name": "Suivre",
                "triggers": [{"on": "state", "device": "meneuse", "test": is_on}],
                "actions": [order(true), {"do": "wait", "seconds": 5}, {"do": "scene", "scene": 4}]
            }},
            "pending": {}
        }))
        .unwrap()
    }

    fn lit(on: bool) -> News {
        let device = DeviceId::new("meneuse").unwrap();
        News::Event(Event { at_ms: 0, device, kind: EventKind::StateChanged(State::Power(on)) })
    }

    /// Les ordres donnés, après un aller-retour en JSON comme dans la maison.
    fn orders(out: &[Output]) -> Vec<bool> {
        let written = out.iter().filter_map(|output| match output {
            Output::Wish(wish) => Some(serde_json::to_string(wish).unwrap()),
            Output::Warning(_) => None,
        });
        written
            .filter_map(|wish| match serde_json::from_str(&wish).unwrap() {
                Wish::Command { command: Command::SetPower(on), .. } => Some(on),
                _ => None,
            })
            .collect()
    }

    fn hear(pilot: &mut Pilot, news: News, ms: u64) -> Vec<Output> {
        let written = serde_json::to_string(&news).unwrap();
        let read: News = serde_json::from_str(&written).unwrap();
        assert_eq!(read, news);
        pilot.hear(read, at(ms))
    }

    #[test]
    fn an_automation_runs_from_the_news_alone() {
        let mut pilot = Pilot::default();
        assert!(orders(&hear(&mut pilot, News::Home(Box::new(surroundings(false))), 0)).is_empty());
        let out = hear(&mut pilot, lit(true), 10);
        assert_eq!(orders(&out), [true]);
        let Some(Output::Wish(Wish::Command { automation, origin, device, .. })) = out.first().cloned() else {
            panic!("{out:?}");
        };
        let reason = "muette".to_owned();
        hear(&mut pilot, News::Failed { automation, origin, device, reason }, 20);
        assert_eq!(pilot.next_wake(), Some(5_010));
        assert_eq!(orders(&pilot.tick(at(5_010))), [false]);
        let out = hear(&mut pilot, News::Traces { ask: 3, id: automation }, 5_020);
        let Some(Output::Wish(Wish::Traces { ask: 3, traces })) = out.first() else { panic!("{out:?}") };
        assert_eq!(traces[0].steps[0].problems[0].reason, "muette");
        assert_eq!(traces[0].steps.len(), 3);
    }

    #[test]
    fn waits_continue_in_another_pilot() {
        let mut first = Pilot::default();
        hear(&mut first, News::Home(Box::new(surroundings(false))), 0);
        let out = hear(&mut first, lit(true), 0);
        let Some(Output::Wish(Wish::Pending(pending))) = out.last().cloned() else { panic!("{out:?}") };
        assert_eq!(pending.len(), 1);

        let mut second = Pilot::default();
        // La lampe est déjà allumée : elle ne relance rien.
        let all = Surroundings { pending, ..surroundings(true) };
        assert!(orders(&hear(&mut second, News::Home(Box::new(all)), 1_000)).is_empty());
        let wake = second.next_wake().unwrap();
        assert_eq!(wake, 11_000, "le temps de recevoir les valeurs");
        assert_eq!(orders(&second.tick(at(wake))), [false]);
    }

    #[test]
    fn lost_news_are_caught_up_once() {
        let mut pilot = Pilot::default();
        hear(&mut pilot, News::Home(Box::new(surroundings(false))), 0);
        let again = News::Home(Box::new(surroundings(true)));
        assert_eq!(orders(&hear(&mut pilot, again.clone(), 10)), [true]);
        assert!(orders(&hear(&mut pilot, again, 20)).is_empty());
        assert_eq!(pilot.next_wake(), Some(5_010), "ce qui est en cours continue");
    }

    #[test]
    fn a_trial_knows_what_a_device_refuses() {
        let mut pilot = Pilot::default();
        let mut all = surroundings(false);
        all.devices.pop();
        let automation = all.automations[&AutomationId(7)].clone();
        hear(&mut pilot, News::Home(Box::new(all)), 0);
        let trial = |trigger| Box::new(Trial { automation: automation.clone(), trigger, time: None, forced: false });
        let out = hear(&mut pilot, News::Trial { ask: 1, trial: trial(0) }, 10);
        let Some(Output::Wish(Wish::Played { ask: 1, trace })) = out.first() else { panic!("{out:?}") };
        assert_eq!(trace.steps[0].problems[0].reason, "l'appareil suiveuse n'existe pas");
        let out = hear(&mut pilot, News::Trial { ask: 2, trial: trial(1) }, 10);
        assert_eq!(out, [Output::Wish(Wish::Unplayable { ask: 2, reason: Unplayable::NoTrigger })]);
    }
}
