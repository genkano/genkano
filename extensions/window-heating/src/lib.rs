//! Baisse le chauffage d'une pièce quand sa fenêtre est ouverte.

use std::collections::BTreeMap;

use rusty_home_kit::{Capability, Command, Event, Extension, State, extension, home, log, save, saved, wake_in};
use serde::{Deserialize, Serialize};

/// La consigne d'une pièce ouverte, en dixièmes de degré : assez pour éviter le gel.
const LOW: i16 = 70;
/// Une fenêtre ouverte un instant ne change rien.
const PATIENCE: u32 = 60;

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
}

extension!(WindowHeating, "manifest.json");

impl Extension for WindowHeating {
    fn start() -> Result<Self, String> {
        // Une mémoire illisible ne vaut pas mieux qu'une mémoire vide.
        let lowered = serde_json::from_slice(&saved()).unwrap_or_default();
        // La maison peut avoir changé pendant l'arrêt.
        wake_in(PATIENCE);
        Ok(Self { lowered })
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::StateChanged(change) => match change.state {
                State::Contact(true) => wake_in(PATIENCE),
                State::Contact(false) | State::TargetTemperature(_) => self.settle(false),
                _ => {}
            },
            Event::Timer => self.settle(true),
            _ => {}
        }
    }
}

impl WindowHeating {
    /// Règle chaque pièce selon ses fenêtres.
    ///
    /// `patient` dit que la maison n'a pas bougé depuis un moment.
    fn settle(&mut self, patient: bool) {
        let rooms = rooms();
        if confirm(&rooms, &mut self.lowered) {
            self.remember();
        }
        for (heater, step) in steps(&rooms, &self.lowered, patient) {
            let target = match step {
                // Noté avant l'envoi : une coupure entre les deux ne perd pas la température.
                Step::Lower { from } => {
                    self.lowered.insert(heater.clone(), Before { target: from, confirmed: false });
                    self.remember();
                    LOW
                }
                Step::Restore { to } => to,
                Step::Forget => {
                    self.lowered.remove(&heater);
                    self.remember();
                    continue;
                }
            };
            match home::send(&heater, Command::SetTargetTemperature(target)) {
                Ok(()) => log::info(&format!("{heater} : consigne à {},{} °C", target / 10, target % 10)),
                Err(refusal) => log::warning(&format!("{heater} : commande refusée, {refusal:?}")),
            }
            // Une remise perdue est renvoyée à la prochaine vérification.
            wake_in(PATIENCE);
        }
    }

    fn remember(&self) {
        match serde_json::to_vec(&self.lowered) {
            Ok(data) if save(&data) => {}
            _ => log::error("La température d'avant n'a pas pu être notée"),
        }
    }
}

/// Une pièce qui a des fenêtres et des chauffages.
#[derive(Debug, Default)]
struct Room {
    /// L'état de chaque fenêtre, ou `None` s'il n'est pas encore connu.
    windows: Vec<Option<bool>>,
    /// La consigne de chaque chauffage, si elle est connue.
    heaters: BTreeMap<String, Option<i16>>,
}

/// Les pièces, d'après les appareils confiés.
fn rooms() -> Vec<Room> {
    let mut rooms: BTreeMap<String, Room> = BTreeMap::new();
    for device in home::devices() {
        let Some(room) = device.room else { continue };
        let room = rooms.entry(room.id).or_default();
        let states = home::states(&device.id);
        for capability in device.capabilities {
            match capability {
                Capability::Contact => room.windows.push(states.iter().find_map(|state| match state {
                    State::Contact(open) => Some(*open),
                    _ => None,
                })),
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
fn steps(rooms: &[Room], lowered: &Lowered, patient: bool) -> Vec<(String, Step)> {
    let mut steps = Vec::new();
    for room in rooms {
        let open = room.windows.contains(&Some(true));
        let closed = room.windows.iter().all(|window| *window == Some(false));
        for (heater, &target) in &room.heaters {
            // Sans consigne connue, il n'y a rien à comparer ni à remettre.
            let Some(target) = target else { continue };
            let step = match lowered.get(heater) {
                None if open && patient && target > LOW => Step::Lower { from: target },
                Some(before) if closed && target == LOW => Step::Restore { to: before.target },
                // La baisse est peut-être encore en route : la remise doit passer après elle.
                Some(before) if closed && !patient && !before.confirmed && target == before.target => {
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

    fn done(windows: &[Option<bool>], target: Option<i16>, before: Option<Before>, patient: bool) -> Option<Step> {
        let room = Room { windows: windows.to_vec(), heaters: [("a".to_owned(), target)].into() };
        let lowered = before.map(|before| ("a".to_owned(), before)).into_iter().collect();
        steps(&[room], &lowered, patient).pop().map(|(_, step)| step)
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
