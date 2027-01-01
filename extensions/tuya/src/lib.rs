//! Les appareils d'un compte Smart Life ou Tuya Smart.
//!
//! Tout ce qui comprend Tuya est dans `crates/tuya`, sans réseau ni WebAssembly : ce
//! fichier le relie à la maison. Genkano garde le compte, signe et
//! chiffre chaque demande : l'extension ne voit jamais son jeton.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use genkano_kit::account::Standing;
use genkano_kit::provider::{self, Availability, Report};
use genkano_kit::{
    Answer, Event, Extension, Order, RequestFailure, StateChange, account, cards, extension, log, network, save, saved,
    wake_in,
};
use genkano_model::DeviceId;
use genkano_tuya::{Call, Controller, Link, Lost, Method, Output, Reply, Request};

/// Une ligne de carte a cent caractères au plus.
const MAX_NAMES: usize = 90;

struct Tuya {
    controller: Controller,
    /// Les demandes en cours, par numéro.
    asked: BTreeMap<u32, Call>,
    /// La connexion ouverte avec le service.
    stream: Option<u32>,
}

impl Extension for Tuya {
    fn start() -> Result<Self, String> {
        let standing = account::state();
        // Sans compte, rien ne reste du précédent.
        let memory = if standing == Standing::Missing { Vec::new() } else { saved() };
        let mut tuya = Self { controller: Controller::new(&memory), asked: BTreeMap::new(), stream: None };
        let outputs = match standing {
            Standing::Missing => {
                save(&[]);
                vec![Output::Devices(Vec::new())]
            }
            Standing::Linked => tuya.controller.start(now_ms()),
            Standing::Expired => tuya.controller.expired(),
        };
        if standing != Standing::Missing {
            tuya.follow(outputs);
        } else {
            outputs.into_iter().for_each(tell);
        }
        Ok(tuya)
    }

    fn handle(&mut self, event: Event) {
        let now_ms = now_ms();
        let outputs = match event {
            Event::Answered(Answer { request, response }) if self.stream == Some(request) => match response {
                Ok(response) if response.status == 101 => self.controller.opened(now_ms),
                Ok(response) => self.controller.received(&String::from_utf8_lossy(&response.body), now_ms),
                Err(_) => {
                    self.stream = None;
                    self.controller.closed(now_ms)
                }
            },
            Event::Answered(Answer { request, response }) => {
                let Some(call) = self.asked.remove(&request) else { return };
                let reply = response.map(|response| Reply { status: response.status, body: response.body });
                self.controller.answered(call, reply.map_err(lost), now_ms)
            }
            Event::Ordered(Order { id, device, command }) => match (DeviceId::new(device), command.try_into()) {
                (Ok(device), Ok(command)) => self.controller.command(id, &device, command, now_ms),
                _ => vec![Output::Failed(id, "la commande est illisible".into())],
            },
            Event::Timer => self.controller.timer(now_ms),
            _ => return,
        };
        self.follow(outputs);
    }
}

impl Tuya {
    /// Fait ce que le contrôleur demande. Une demande refusée par l'hôte lui revient
    /// aussitôt.
    fn follow(&mut self, outputs: Vec<Output>) {
        let now_ms = now_ms();
        let mut outputs = VecDeque::from(outputs);
        let mut expired = false;
        while let Some(output) = outputs.pop_front() {
            match output {
                Output::Fetch(call, request) => match network::fetch(&asked(request)) {
                    Ok(number) => drop(self.asked.insert(number, call)),
                    Err(network::Refusal::NotAllowed) if account::state() == Standing::Expired => {
                        // Une fois suffit : il ne demande plus rien ensuite.
                        if !std::mem::replace(&mut expired, true) {
                            log::warning("le compte Tuya est à relier de nouveau");
                            self.hang();
                            outputs.extend(self.controller.expired());
                        }
                    }
                    Err(network::Refusal::TooMany) => {
                        outputs.extend(self.controller.answered(call, Err(Lost::Busy), now_ms));
                    }
                    Err(refusal) => {
                        log::warning(&format!("demande refusée : {refusal:?}"));
                        outputs.extend(self.controller.answered(call, Err(Lost::Forbidden), now_ms));
                    }
                },
                Output::Connect(url) => match network::connect(&url, &[]) {
                    Ok(number) => self.stream = Some(number),
                    Err(refusal) => {
                        log::warning(&format!("connexion refusée : {refusal:?}"));
                        outputs.extend(self.controller.closed(now_ms));
                    }
                },
                Output::Say(text) => {
                    // Une connexion coupée s'annonce d'elle-même.
                    if let Some(number) = self.stream
                        && let Err(refusal) = network::send(number, &text)
                        && refusal != network::Refusal::Invalid
                    {
                        log::warning(&format!("message non envoyé : {refusal:?}"));
                    }
                }
                Output::Save => {
                    if !save(&self.controller.saved()) {
                        log::error("mémoire pleine : sans Internet, les appareils seront oubliés au redémarrage");
                    }
                }
                other => tell(other),
            }
        }
        if let Some(link) = self.controller.link() {
            show(link);
        }
        if let Some(at_ms) = self.controller.wake_ms() {
            let seconds = at_ms.saturating_sub(now_ms).div_ceil(1000);
            wake_in(u32::try_from(seconds).unwrap_or(u32::MAX));
        }
    }

    fn hang(&mut self) {
        if let Some(number) = self.stream.take() {
            network::close(number);
        }
    }
}

/// Montre où en est la liaison : sans cela, une panne ne se lirait que dans le journal.
fn show(Link { state, trouble, devices, unknown }: Link) {
    let state = cards::Line { important: trouble, ..cards::line("État", &state) };
    let mut lines = vec![state, cards::line("Appareils", &devices.to_string())];
    if !unknown.is_empty() {
        // Le genre aide à savoir quoi ajouter ensuite.
        let names = unknown.join(", ");
        let short: String = names.chars().take(MAX_NAMES).collect();
        let more = if short == names { "" } else { "…" };
        lines.push(cards::line("Pas encore pris en charge", &format!("{short}{more}")));
    }
    let card = cards::Card { id: "link".into(), title: "Liaison avec Tuya".into(), lines, buttons: Vec::new() };
    if let Err(refusal) = cards::show(&[card]) {
        log::warning(&format!("carte refusée : {refusal:?}"));
    }
}

/// Dit à la maison ce qui la concerne.
fn tell(output: Output) {
    match output {
        Output::Devices(devices) => {
            let devices: Vec<_> = devices.into_iter().map(Into::into).collect();
            if let Err(refusal) = provider::offer(&devices) {
                log::error(&format!("liste d'appareils refusée : {refusal:?}"));
            }
        }
        Output::State(device, state) => {
            provider::tell(&[Report::State(StateChange { device: device.into(), state: state.into() })]);
        }
        Output::Available(device, online) => {
            provider::tell(&[Report::Available(Availability { device: device.into(), online })]);
        }
        Output::Sent(order, expected) => provider::sent(order, expected.into()),
        Output::Failed(order, reason) => provider::failed(order, &reason),
        Output::Warning(warning) => log::warning(&warning),
        Output::Fetch(..) | Output::Connect(..) | Output::Say(_) | Output::Save => {}
    }
}

fn lost(failure: RequestFailure) -> Lost {
    match failure {
        RequestFailure::Unreachable => Lost::Unreachable,
        RequestFailure::TooSlow => Lost::TooSlow,
        RequestFailure::TooBig => Lost::TooBig,
    }
}

fn asked(Request { method, url, body }: Request) -> network::Request {
    let method = match method {
        Method::Get => network::Method::Get,
        Method::Post => network::Method::Post,
    };
    network::Request { method, url, headers: Vec::new(), body }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

extension!(Tuya, "manifest.json");
