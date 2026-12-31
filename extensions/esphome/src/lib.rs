//! Les appareils ESPHome de Rusty Home. Cette extension est livrée avec lui.
//!
//! Tout ce qui comprend ESPHome est dans `crates/esphome`, sans réseau ni
//! WebAssembly : ce fichier le relie à la maison.

use std::time::{SystemTime, UNIX_EPOCH};

use rusty_home_esphome::{Controller, House, Output};
use rusty_home_kit::provider::{self, Availability, Report};
use rusty_home_kit::{
    Ask, EsphomeLink, EsphomeMessage, Event, Extension, Order, StateChange, esphome, extension, home, log, save, saved,
};
use rusty_home_model::{DeviceId, DeviceStates};

/// La place que l'hôte donne à une extension.
const MEMORY: usize = 64 * 1024;

struct Esphome(Controller);

extension!(Esphome, "manifest.json");

/// La maison, telle que l'extension a le droit de la voir.
struct Rooms;

impl House for Rooms {
    fn knows(&self, device: &DeviceId) -> bool {
        home::devices().iter().any(|seen| seen.id == device.as_str())
    }

    fn states(&self, device: &DeviceId) -> DeviceStates {
        let mut states = DeviceStates::default();
        for state in home::states(device.as_str()).into_iter().filter_map(|state| state.try_into().ok()) {
            states.set(state);
        }
        states
    }
}

impl Extension for Esphome {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::new(&saved())))
    }

    fn handle(&mut self, event: Event) {
        let controller = &mut self.0;
        let outputs = match event {
            Event::EsphomeBoards(boards) => controller.boards(boards),
            Event::Esphome(EsphomeLink { board, online }) => controller.link(&board, online, now_ms()),
            Event::EsphomeMessage(EsphomeMessage { board, kind, payload }) => {
                controller.message(&board, kind, &payload, now_ms(), &Rooms)
            }
            Event::StateChanged(StateChange { device, .. }) => match DeviceId::new(device) {
                Ok(device) => controller.changed(&device, &Rooms),
                Err(_) => return,
            },
            Event::Ordered(order) => ordered(controller, order),
            Event::Asked(Ask { id, wish }) => match wish.try_into() {
                Ok(request) => controller.request(id, request, &Rooms),
                Err(error) => vec![Output::Answer(id, Err(error))],
            },
            _ => return,
        };
        self.tell(outputs);
    }
}

fn ordered(controller: &mut Controller, Order { id, device, command }: Order) -> Vec<Output> {
    match (DeviceId::new(device), command.try_into()) {
        (Ok(device), Ok(command)) => controller.command(id, &device, command),
        _ => vec![Output::Failed(id, "la commande est illisible".into())],
    }
}

impl Esphome {
    /// Transmet à la maison ce que le contrôleur a compris, dans le même ordre.
    fn tell(&self, outputs: Vec<Output>) {
        let mut reports = Vec::new();
        for output in outputs {
            let report = match output {
                Output::State(device, state) => {
                    Report::State(StateChange { device: device.into(), state: state.into() })
                }
                Output::Available(device, online) => Report::Available(Availability { device: device.into(), online }),
                other => {
                    flush(&mut reports);
                    self.act(other);
                    continue;
                }
            };
            reports.push(report);
        }
        flush(&mut reports);
    }

    fn act(&self, output: Output) {
        match output {
            Output::Online(online) => provider::reachable(online),
            Output::Devices(devices) => {
                let devices: Vec<_> = devices.into_iter().map(Into::into).collect();
                if let Err(refusal) = provider::offer(&devices) {
                    log::error(&format!("liste d'appareils refusée : {refusal:?}"));
                }
            }
            Output::Network(network) => {
                if let Err(refusal) = provider::describe(&network.into()) {
                    log::error(&format!("réseau refusé : {refusal:?}"));
                }
            }
            // Le message perdu apparaît comme une commande non confirmée.
            Output::Send { board, kind, payload } => {
                if let Err(refusal) = esphome::send(&board, kind, &payload) {
                    log::warning(&format!("message non envoyé à l'appareil {board} : {refusal:?}"));
                }
            }
            Output::Sent(order, expected) => provider::sent(order, expected.into()),
            Output::Failed(order, reason) => provider::failed(order, &reason),
            Output::Command(device, command) => {
                if let Err(refusal) = home::send(device.as_str(), command.into()) {
                    log::warning(&format!("commande d'un écran refusée pour {device} : {refusal:?}"));
                }
            }
            Output::Answer(ask, result) => provider::answer(ask, result.map_err(Into::into)),
            Output::Save => {
                if !save(&self.0.saved(MEMORY)) {
                    log::error("mémoire pleine : les derniers choix seront oubliés au redémarrage");
                }
            }
            Output::Warning(warning) => log::warning(&warning),
            Output::State(..) | Output::Available(..) => {}
        }
    }
}

fn flush(reports: &mut Vec<Report>) {
    if !reports.is_empty() {
        provider::tell(&std::mem::take(reports));
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}
