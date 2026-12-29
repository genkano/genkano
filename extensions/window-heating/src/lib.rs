//! Baisse le chauffage d'une pièce quand sa fenêtre est ouverte.

use std::collections::BTreeMap;

use rusty_home_kit::{Capability, Command, Event, Extension, State, extension, home, log, save, saved, wake_in};
use serde::{Deserialize, Serialize};

/// La consigne d'une pièce ouverte, en dixièmes de degré : assez pour éviter le gel.
const LOW: i16 = 70;
/// Le temps entre deux vérifications, en secondes.
const CHECK: u32 = 30;
/// Une fenêtre ouverte un instant ne change rien : il faut ce nombre de
/// vérifications sans mouvement, soit de 60 à 90 secondes.
const PATIENCE: u8 = 3;
/// Au démarrage, toute la maison attend.
const EVERYTHING: &str = "";

/// Un chauffage baissé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Before {
    /// La température à remettre.
    target: i16,
    /// Le chauffage a bien annoncé la consigne basse. Un modèle à pile peut tarder.
    confirmed: bool,
}

/// Les chauffages baissés.
type Lowered = BTreeMap<String, Before>;

struct WindowHeating {
    lowered: Lowered,
    /// Les appareils qui viennent de bouger, avec les vérifications à attendre.
    /// Chacun a son attente : une porte qui bat ne retarde pas les autres pièces.
    busy: BTreeMap<String, u8>,
    /// La dernière consigne envoyée à chaque chauffage.
    sent: BTreeMap<String, i16>,
}

extension!(WindowHeating, "manifest.json");

impl Extension for WindowHeating {
    fn start() -> Result<Self, String> {
        // Une mémoire illisible ne vaut pas mieux qu'une mémoire vide.
        let lowered = serde_json::from_slice(&saved()).unwrap_or_default();
        let mut started = Self { lowered, busy: BTreeMap::new(), sent: BTreeMap::new() };
        started.wait(EVERYTHING);
        Ok(started)
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::StateChanged(change) => {
                if let State::Contact(_) = change.state {
                    self.wait(&change.device);
                }
            }
            Event::Timer => {
                self.busy.retain(|_, checks| {
                    *checks -= 1;
                    *checks > 0
                });
                if !self.busy.is_empty() {
                    wake_in(CHECK);
                }
            }
            _ => return,
        }
        self.settle();
    }
}

impl WindowHeating {
    /// Attend que cet appareil ne bouge plus.
    fn wait(&mut self, device: &str) {
        // Un second appel repousserait la vérification déjà prévue.
        if self.busy.is_empty() {
            wake_in(CHECK);
        }
        self.busy.insert(device.to_owned(), PATIENCE);
    }

    /// Règle chaque pièce selon ses fenêtres.
    fn settle(&mut self) {
        let rooms = rooms(&self.busy);
        if confirm(&rooms, &mut self.lowered) {
            self.remember();
        }
        for (heater, step) in steps(&rooms, &self.lowered) {
            let target = match step {
                Step::Lower { .. } => LOW,
                Step::Restore { to } => to,
                Step::Forget => {
                    self.lowered.remove(&heater);
                    self.remember();
                    continue;
                }
            };
            // Un chauffage à pile peut tarder : sa consigne n'est renvoyée qu'après un moment.
            if self.busy.contains_key(&heater) && self.sent.get(&heater) == Some(&target) {
                continue;
            }
            if let Step::Lower { from } = step {
                // Noté avant l'envoi : une coupure entre les deux ne perd pas la température.
                self.lowered.insert(heater.clone(), Before { target: from, confirmed: false });
                self.remember();
            }
            match home::send(&heater, Command::SetTargetTemperature(target)) {
                Ok(()) => log::info(&format!("{heater} : consigne à {},{} °C", target / 10, target % 10)),
                Err(refusal) => log::warning(&format!("{heater} : commande refusée, {refusal:?}")),
            }
            self.wait(&heater);
            self.sent.insert(heater, target);
        }
    }

    fn remember(&self) {
        match serde_json::to_vec(&self.lowered) {
            Ok(data) if save(&data) => {}
            _ => log::error("La température d'avant n'a pas pu être notée"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Window {
    /// Vide si son état n'est pas encore connu.
    open: Option<bool>,
    /// Elle n'a pas bougé depuis un moment.
    still: bool,
}

/// Une pièce qui a des fenêtres et des chauffages.
#[derive(Debug, Default)]
struct Room {
    windows: Vec<Window>,
    /// La consigne de chaque chauffage, si elle est connue.
    heaters: BTreeMap<String, Option<i16>>,
}

/// Les pièces, d'après les appareils confiés.
fn rooms(busy: &BTreeMap<String, u8>) -> Vec<Room> {
    let mut rooms: BTreeMap<String, Room> = BTreeMap::new();
    for device in home::devices() {
        let Some(room) = device.room else { continue };
        let room = rooms.entry(room.id).or_default();
        let states = home::states(&device.id);
        for capability in device.capabilities {
            match capability {
                Capability::Contact => {
                    let open = states.iter().find_map(|state| match state {
                        State::Contact(open) => Some(*open),
                        _ => None,
                    });
                    let still = !busy.contains_key(EVERYTHING) && !busy.contains_key(&device.id);
                    room.windows.push(Window { open, still });
                }
                Capability::TargetTemperature => {
                    let target = states.iter().find_map(|state| match state {
                        State::TargetTemperature(target) => Some(*target),
                        _ => None,
                    });
                    room.heaters.insert(device.id.clone(), target);
                }
                _ => {}
            }
        }
    }
    rooms.into_values().collect()
}

/// Ce qu'il faut faire d'un chauffage.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Lower {
        from: i16,
    },
    Restore {
        to: i16,
    },
    /// Il a retrouvé sa température, ou quelqu'un l'a réglé : ce choix reste.
    Forget,
}

/// Note les chauffages qui ont annoncé la consigne basse. Rend vrai si l'un d'eux est nouveau.
fn confirm(rooms: &[Room], lowered: &mut Lowered) -> bool {
    let mut changed = false;
    for (heater, target) in rooms.iter().flat_map(|room| &room.heaters) {
        if *target == Some(LOW)
            && let Some(before) = lowered.get_mut(heater).filter(|before| !before.confirmed)
        {
            before.confirmed = true;
            changed = true;
        }
    }
    changed
}

/// Compare chaque pièce à ce qui a été baissé.
fn steps(rooms: &[Room], lowered: &Lowered) -> Vec<(String, Step)> {
    let mut steps = Vec::new();
    for room in rooms {
        let open = room.windows.iter().any(|window| window.open == Some(true) && window.still);
        let closed = room.windows.iter().all(|window| window.open == Some(false));
        let still = room.windows.iter().all(|window| window.still);
        for (heater, &target) in &room.heaters {
            // Sans consigne connue, il n'y a rien à comparer ni à remettre.
            let Some(target) = target else { continue };
            let step = match lowered.get(heater) {
                None if open && target > LOW => Step::Lower { from: target },
                Some(before) if closed && target == LOW => Step::Restore { to: before.target },
                // La baisse est peut-être encore en route : la remise doit passer après elle.
                Some(before) if closed && !still && !before.confirmed && target == before.target => {
                    Step::Restore { to: target }
                }
                Some(_) if closed => Step::Forget,
                _ => continue,
            };
            steps.push((heater.clone(), step));
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: Option<Before> = Some(Before { target: 200, confirmed: true });
    const SENT: Option<Before> = Some(Before { target: 200, confirmed: false });

    fn done(windows: &[Option<bool>], target: Option<i16>, before: Option<Before>, still: bool) -> Option<Step> {
        let windows = windows.iter().map(|&open| Window { open, still }).collect();
        let room = Room { windows, heaters: [("a".to_owned(), target)].into() };
        let lowered = before.map(|before| ("a".to_owned(), before)).into_iter().collect();
        steps(&[room], &lowered).pop().map(|(_, step)| step)
    }

    #[test]
    fn an_open_window_lowers_the_heating_once() {
        let window = [Some(false), Some(true)];
        assert_eq!(done(&window, Some(200), None, true), Some(Step::Lower { from: 200 }));
        assert_eq!(done(&window, Some(200), None, false), None);
        assert_eq!(done(&window, Some(LOW), SEEN, true), None);
        // Un chauffage déjà bas n'a pas de température à retrouver.
        assert_eq!(done(&window, Some(50), None, true), None);
    }

    #[test]
    fn a_closed_window_gives_the_temperature_back() {
        assert_eq!(done(&[Some(false)], Some(LOW), SEEN, false), Some(Step::Restore { to: 200 }));
        assert_eq!(done(&[Some(false)], Some(200), SEEN, false), Some(Step::Forget));
        // Une seule des deux est fermée.
        assert_eq!(done(&[Some(false), Some(true)], Some(LOW), SEEN, false), None);
    }

    #[test]
    fn a_slow_heater_is_not_left_low() {
        assert_eq!(done(&[Some(false)], Some(200), SENT, false), Some(Step::Restore { to: 200 }));
        assert_eq!(done(&[Some(false)], Some(200), SENT, true), Some(Step::Forget));
        let room = |target| Room { windows: vec![], heaters: [("a".to_owned(), Some(target))].into() };
        let mut lowered: Lowered = SENT.map(|before| ("a".to_owned(), before)).into_iter().collect();
        assert!(!confirm(&[room(200)], &mut lowered));
        assert!(confirm(&[room(LOW)], &mut lowered) && !confirm(&[room(LOW)], &mut lowered));
        assert_eq!(lowered.get("a"), SEEN.as_ref());
    }

    #[test]
    fn a_person_keeps_the_last_word() {
        assert_eq!(done(&[Some(true)], Some(180), SEEN, true), None);
        assert_eq!(done(&[Some(false)], Some(180), SEEN, false), Some(Step::Forget));
        assert_eq!(done(&[Some(false)], Some(180), SENT, false), Some(Step::Forget));
    }

    #[test]
    fn nothing_is_decided_without_knowing() {
        assert_eq!(done(&[None], Some(LOW), SEEN, true), None);
        assert_eq!(done(&[Some(false)], None, SEEN, true), None);
        // Une pièce sans fenêtre ne demande rien.
        assert_eq!(done(&[], Some(200), None, true), None);
    }
}
