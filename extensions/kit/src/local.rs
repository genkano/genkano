//! Relie à la maison un [`Controller`], qui parle à des appareils du réseau.

use std::time::{SystemTime, UNIX_EPOCH};

use genkano_link::local::{self, Controller, Output};
use genkano_model::DeviceId;

use crate::provider::{self, Availability, Report};
use crate::{Ask, Event, Order, PeerData, PeerLine, PeerOpened, StateChange, Tap, cards, log, peers, save, wake_in};

/// Transmet un évènement, puis fait ce que le contrôleur demande.
pub fn handle(controller: &mut impl Controller, event: Event) {
    let now_ms = now_ms();
    let outputs = match event {
        Event::Peers(all) => {
            let all = all.into_iter().map(|peer| local::Peer { id: peer.id, name: peer.name });
            controller.peers(all.collect(), now_ms)
        }
        Event::PeerOpened(PeerOpened { line, certificate }) => controller.opened(&line.into(), &certificate, now_ms),
        Event::PeerClosed(line) => controller.closed(&line.into(), now_ms),
        Event::PeerData(PeerData { line, data }) => controller.received(&line.into(), &data, now_ms),
        Event::Ordered(Order { id, device, command }) => match (DeviceId::new(device), command.try_into()) {
            (Ok(device), Ok(command)) => controller.command(id, &device, command, now_ms),
            _ => vec![Output::Failed(id, "la commande est illisible".into())],
        },
        Event::Asked(Ask { id, wish }) => match wish.try_into() {
            Ok(request) => controller.request(id, request, now_ms),
            Err(error) => vec![Output::Answer(id, Err(error))],
        },
        Event::Tapped(Tap { card, button }) => controller.tapped(&card, &button),
        Event::Timer => controller.timer(now_ms),
        _ => return,
    };
    for output in outputs {
        act(controller, output);
    }
    if let Some(at_ms) = controller.wake_ms() {
        let seconds = at_ms.saturating_sub(now_ms).div_ceil(1000);
        wake_in(u32::try_from(seconds).unwrap_or(u32::MAX));
    }
}

fn act(controller: &impl Controller, output: Output) {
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
        Output::State(device, state) => {
            provider::tell(&[Report::State(StateChange { device: device.into(), state: state.into() })]);
        }
        Output::Available(device, online) => {
            provider::tell(&[Report::Available(Availability { device: device.into(), online })]);
        }
        Output::Open(line) => {
            if let Err(refusal) = peers::open(&line.into()) {
                log::warning(&format!("connexion refusée : {refusal:?}"));
            }
        }
        Output::Close(line) => peers::close(&line.into()),
        // Une connexion coupée s'annonce d'elle-même.
        Output::Send(line, data) => {
            if let Err(refusal) = peers::send(&line.into(), &data)
                && refusal != peers::Refusal::Offline
            {
                log::warning(&format!("message non envoyé : {refusal:?}"));
            }
        }
        Output::Wake(peer, hardware) => {
            if let Err(refusal) = peers::wake(&peer, &hardware) {
                log::warning(&format!("appareil non réveillé : {refusal:?}"));
            }
        }
        Output::Sent(order, expected) => provider::sent(order, expected.into()),
        Output::Failed(order, reason) => provider::failed(order, &reason),
        Output::Answer(ask, result) => provider::answer(ask, result.map_err(Into::into)),
        Output::Cards(all) => {
            let all: Vec<_> = all.into_iter().map(card).collect();
            if let Err(refusal) = cards::show(&all) {
                log::warning(&format!("cartes refusées : {refusal:?}"));
            }
        }
        Output::Save => {
            if !save(&controller.saved()) {
                log::error("mémoire pleine : les derniers appareils reliés seront oubliés au redémarrage");
            }
        }
        Output::Warning(warning) => log::warning(&warning),
    }
}

fn card(local::Card { id, title, lines, buttons }: local::Card) -> cards::Card {
    cards::Card {
        id,
        title: title.chars().take(60).collect(),
        lines: lines.iter().map(|(label, value)| cards::line(label, value)).collect(),
        buttons: buttons.into_iter().map(|(id, label)| cards::Button { id: id.into(), label: label.into() }).collect(),
    }
}

impl From<PeerLine> for local::Line {
    fn from(PeerLine { peer, port }: PeerLine) -> Self {
        Self { peer, port }
    }
}

impl From<local::Line> for PeerLine {
    fn from(local::Line { peer, port }: local::Line) -> Self {
        Self { peer, port }
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}
