//! Les appareils Zigbee de Rusty Home. Cette extension est livrée avec lui.
//!
//! Tout ce qui comprend Zigbee2MQTT est dans `crates/zigbee`, sans réseau ni
//! WebAssembly : ce fichier le relie à la maison.

use std::time::{SystemTime, UNIX_EPOCH};

use rusty_home_kit::provider::{self, Availability, Report};
use rusty_home_kit::{Ask, Event, Extension, Message, Order, Press, StateChange, extension, log, mqtt, wake_in};
use rusty_home_model::DeviceId;
use rusty_home_zigbee::{Bridge, Output};

/// Le réglage `base_topic` de Zigbee2MQTT. La fiche ne permet que ces sujets.
const BASE: &str = "zigbee2mqtt";
/// Secondes avant de chercher les demandes sans réponse, ou les longs silences.
const WAITING: u32 = 1;
const QUIET: u32 = 30;

struct Zigbee(Bridge);

extension!(Zigbee, "manifest.json");

impl Extension for Zigbee {
    fn start() -> Result<Self, String> {
        wake_in(QUIET);
        Ok(Self(Bridge::new(BASE.into())))
    }

    fn handle(&mut self, event: Event) {
        let bridge = &mut self.0;
        let was_waiting = bridge.is_waiting();
        let mut woken = false;
        let outputs = match event {
            Event::Broker(true) => bridge.connected(),
            Event::Broker(false) => bridge.disconnected(now_ms()),
            Event::Message(Message { topic, payload, retained: true }) => bridge.retained(&topic, &payload, now_ms()),
            Event::Message(Message { topic, payload, .. }) => bridge.message(&topic, &payload, now_ms()),
            Event::Ordered(order) => ordered(bridge, order),
            Event::Asked(Ask { id, wish }) => match wish.try_into() {
                Ok(request) => bridge.request(id, &request, now_ms()),
                Err(error) => vec![Output::Answer(id, Err(error))],
            },
            Event::Timer => {
                woken = true;
                bridge.expire(now_ms())
            }
            _ => return,
        };
        // Un message ordinaire ne repousse pas le réveil.
        if woken || was_waiting != bridge.is_waiting() {
            wake_in(if bridge.is_waiting() { WAITING } else { QUIET });
        }
        tell(outputs);
    }
}

fn ordered(bridge: &Bridge, Order { id, device, command }: Order) -> Vec<Output> {
    match (DeviceId::new(device), command.try_into()) {
        (Ok(device), Ok(command)) => bridge.command(id, &device, command),
        _ => vec![Output::Failed(id, "la commande est illisible".into())],
    }
}

/// Transmet à la maison ce que le pont a compris, dans le même ordre.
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
        // Le message perdu apparaît comme une commande non confirmée.
        Output::Publish { topic, payload } => {
            if let Err(refusal) = mqtt::publish(&topic, payload.as_bytes()) {
                log::warning(&format!("message MQTT non envoyé : {refusal:?}"));
            }
        }
        Output::Subscribe(topic) => {
            if let Err(refusal) = mqtt::subscribe(&topic) {
                log::error(&format!("sujet MQTT non suivi : {refusal:?}"));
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
