//! Les appareils Matter de Rusty Home. Cette extension est livrée avec lui.
//!
//! Tout ce qui comprend matterjs-server est dans `crates/matter`, sans réseau ni
//! WebAssembly : ce fichier le relie à la maison.

use std::time::{SystemTime, UNIX_EPOCH};

use rusty_home_kit::provider::{self, Availability, Report};
use rusty_home_kit::{Ask, Event, Extension, Order, Press, StateChange, extension, log, matter, wake_in};
use rusty_home_matter::{Controller, Output};
use rusty_home_model::DeviceId;

/// Secondes avant de chercher les demandes sans réponse.
const WAITING: u32 = 1;

struct Matter(Controller);

extension!(Matter, "manifest.json");

impl Extension for Matter {
    fn start() -> Result<Self, String> {
        Ok(Self(Controller::default()))
    }

    fn handle(&mut self, event: Event) {
        let controller = &mut self.0;
        let was_waiting = controller.is_waiting();
        let mut woken = false;
        let outputs = match event {
            // Le serveur se présente de lui-même.
            Event::Matter(true) => return,
            Event::Matter(false) => controller.disconnected(),
            Event::MatterMessage(message) => controller.message(&message, now_ms()),
            Event::Ordered(order) => ordered(controller, order),
            Event::Asked(Ask { id, wish }) => match wish.try_into() {
                Ok(request) => controller.request(id, request, now_ms()),
                Err(error) => vec![Output::Answer(id, Err(error))],
            },
            Event::Timer => {
                woken = true;
                controller.expire(now_ms())
            }
            _ => return,
        };
        // Un message ordinaire ne repousse pas le réveil.
        if controller.is_waiting() && (woken || !was_waiting) {
            wake_in(WAITING);
        }
        tell(outputs);
    }
}

fn ordered(controller: &mut Controller, Order { id, device, command }: Order) -> Vec<Output> {
    match (DeviceId::new(device), command.try_into()) {
        (Ok(device), Ok(command)) => controller.command(id, &device, command),
        _ => vec![Output::Failed(id, "la commande est illisible".into())],
    }
}

/// Transmet à la maison ce que le contrôleur a compris, dans le même ordre.
fn tell(outputs: Vec<Output>) {
    let mut reports = Vec::new();
    for output in outputs {
        let report = match output {
            Output::State(device, state) => Report::State(StateChange { device: device.into(), state: state.into() }),
            Output::Action(device, action) => Report::Pressed(Press { device: device.into(), action }),
            Output::Available(device, online) => Report::Available(Availability { device: device.into(), online }),
            other => {
                flush(&mut reports);
                act(other);
                continue;
            }
        };
        reports.push(report);
    }
    flush(&mut reports);
}

fn flush(reports: &mut Vec<Report>) {
    if !reports.is_empty() {
        provider::tell(&std::mem::take(reports));
    }
}

fn act(output: Output) {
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
        // Le message perdu apparaît comme une commande non confirmée. Il peut
        // contenir un code d'association : il reste hors du journal.
        Output::Send(message) => {
            if let Err(refusal) = matter::send(&message) {
                log::warning(&format!("message non envoyé au serveur Matter : {refusal:?}"));
            }
        }
        Output::Sent(order, expected) => provider::sent(order, expected.into()),
        Output::Failed(order, reason) => provider::failed(order, &reason),
        Output::Answer(ask, result) => provider::answer(ask, result.map_err(Into::into)),
        Output::Warning(warning) => log::warning(&warning),
        Output::State(..) | Output::Action(..) | Output::Available(..) => {}
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}
