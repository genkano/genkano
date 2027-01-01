//! Les prises et les caméras d'un compte Wyze.
//!
//! Tout ce qui comprend Wyze est dans `crates/wyze`, sans réseau ni WebAssembly : ce
//! fichier le relie à la maison. Genkano garde le compte et son jeton, que
//! l'extension ne voit jamais, et ne reçoit jamais l'image d'une caméra.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use genkano_kit::account::Standing;
use genkano_kit::provider::{self, Availability, Report};
use genkano_kit::{
    Answer, Candidate, Event, Extension, Header, Order, RequestFailure, Signal, Signaling, StateChange, Viewing,
    account, cards, extension, live, log, network, save, saved, wake_in,
};
use genkano_model::DeviceId;
use genkano_wyze::{self as wyze, Call, Controller, Link, Lost, Output, Reply, Request};

struct Wyze {
    controller: Controller,
    /// Les demandes en cours, par numéro.
    asked: BTreeMap<u32, Call>,
    /// La connexion de chaque personne qui regarde une caméra.
    lines: BTreeMap<u32, u64>,
}

impl Extension for Wyze {
    fn start() -> Result<Self, String> {
        let standing = account::state();
        // Sans compte, rien ne reste du précédent.
        let memory = if standing == Standing::Missing { Vec::new() } else { saved() };
        let mut running = Self { controller: Controller::new(&memory), asked: BTreeMap::new(), lines: BTreeMap::new() };
        match standing {
            Standing::Missing => {
                save(&[]);
                tell(Output::Devices(Vec::new(), Vec::new()));
            }
            Standing::Linked => {
                let outputs = running.controller.start(now_ms());
                running.follow(outputs);
            }
            Standing::Expired => {
                let outputs = running.controller.expired();
                running.follow(outputs);
            }
        }
        Ok(running)
    }

    fn handle(&mut self, event: Event) {
        let now_ms = now_ms();
        let outputs = match event {
            Event::Answered(Answer { request, response }) if self.lines.contains_key(&request) => {
                let Some(&viewer) = self.lines.get(&request) else { return };
                match response {
                    Ok(response) if response.status == 101 => self.controller.opened(viewer),
                    Ok(response) => self.controller.received(viewer, &String::from_utf8_lossy(&response.body)),
                    Err(_) => {
                        self.lines.remove(&request);
                        self.controller.closed(viewer)
                    }
                }
            }
            Event::Answered(Answer { request, response }) => {
                let Some(call) = self.asked.remove(&request) else { return };
                let reply = response.map(|response| Reply { status: response.status, body: response.body });
                let mut outputs = self.controller.answered(&call, reply.map_err(lost), now_ms);
                // L'hôte vient peut-être d'apprendre que Wyze ne veut plus du compte : la
                // prochaine lecture le dirait trop tard.
                if account::state() == Standing::Expired {
                    outputs.retain(|output| !matches!(output, Output::Fetch(..)));
                    outputs.extend(self.controller.expired());
                }
                outputs
            }
            Event::Ordered(Order { id, device, command }) => match (DeviceId::new(device), command.try_into()) {
                (Ok(device), Ok(command)) => self.controller.command(id, &device, command, now_ms),
                _ => vec![Output::Failed(id, "la commande est illisible".into())],
            },
            Event::Watched(Viewing { id, device }) => self.controller.watch(id, &device, now_ms),
            Event::Signaled(Signaling { viewing, signal }) => self.controller.say(viewing, heard(signal), now_ms),
            Event::Unwatched(viewer) => self.controller.leave(viewer),
            Event::Timer => self.controller.timer(now_ms),
            _ => return,
        };
        self.follow(outputs);
    }
}

impl Wyze {
    fn line(&self, viewer: u64) -> Option<u32> {
        self.lines.iter().find(|(_, known)| **known == viewer).map(|(number, _)| *number)
    }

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
                            log::warning("le compte Wyze est à relier de nouveau");
                            outputs.extend(self.controller.expired());
                        }
                    }
                    Err(refusal) => {
                        log::warning(&format!("demande refusée : {refusal:?}"));
                        outputs.extend(self.controller.answered(&call, Err(Lost::Forbidden), now_ms));
                    }
                },
                Output::Connect(viewer, url) => match network::connect(&url, &[]) {
                    Ok(number) => drop(self.lines.insert(number, viewer)),
                    Err(refusal) => {
                        // L'adresse est signée : elle ne va pas dans le journal.
                        log::warning(&format!("connexion d'une caméra refusée : {refusal:?}"));
                        outputs.extend(self.controller.closed(viewer));
                    }
                },
                Output::Say(viewer, text) => {
                    // Une connexion coupée s'annonce d'elle-même.
                    if let Some(number) = self.line(viewer)
                        && let Err(refusal) = network::send(number, &text)
                        && refusal != network::Refusal::Invalid
                    {
                        log::warning(&format!("message non envoyé à une caméra : {refusal:?}"));
                    }
                }
                Output::Hang(viewer) => {
                    if let Some(number) = self.line(viewer) {
                        self.lines.remove(&number);
                        network::close(number);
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
}

/// Un message du navigateur, tel que Wyze le comprend.
fn heard(signal: Signal) -> wyze::Signal {
    match signal {
        Signal::Offer(sdp) => wyze::Signal::Offer(sdp),
        Signal::Answer(sdp) => wyze::Signal::Answer(sdp),
        Signal::Candidate(Candidate { candidate, sdp_mid, sdp_line }) => {
            wyze::Signal::Candidate(wyze::Candidate { candidate, mid: sdp_mid, line: sdp_line })
        }
    }
}

/// Un message de la caméra, tel que Genkano le comprend.
fn said(signal: wyze::Signal) -> Signal {
    match signal {
        wyze::Signal::Offer(sdp) => Signal::Offer(sdp),
        wyze::Signal::Answer(sdp) => Signal::Answer(sdp),
        wyze::Signal::Candidate(wyze::Candidate { candidate, mid, line }) => {
            Signal::Candidate(Candidate { candidate, sdp_mid: mid, sdp_line: line })
        }
    }
}

/// Montre où en est la liaison : sans cela, une panne ne se lirait que dans le journal.
fn show(Link { state, trouble, devices }: Link) {
    let state = cards::Line { important: trouble, ..cards::line("État", &state) };
    let lines = vec![state, cards::line("Appareils", &devices.to_string())];
    let card = cards::Card { id: "link".into(), title: "Liaison avec Wyze".into(), lines, buttons: Vec::new() };
    if let Err(refusal) = cards::show(&[card]) {
        log::warning(&format!("carte refusée : {refusal:?}"));
    }
}

/// Dit à la maison ce qui la concerne.
fn tell(output: Output) {
    match output {
        Output::Devices(devices, cameras) => {
            let devices: Vec<_> = devices.into_iter().map(Into::into).collect();
            if let Err(refusal) = provider::offer(&devices) {
                log::error(&format!("liste d'appareils refusée : {refusal:?}"));
            }
            let cameras: Vec<String> = cameras.into_iter().map(Into::into).collect();
            if let Err(refusal) = live::offer(&cameras) {
                log::error(&format!("liste de caméras refusée : {refusal:?}"));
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
        Output::Ready(viewer, servers) => {
            let servers = servers.into_iter().map(|server| live::IceServer {
                url: server.url,
                username: server.username,
                credential: server.credential,
            });
            live::ready(viewer, &servers.collect::<Vec<_>>());
        }
        Output::Tell(viewer, signal) => live::tell(viewer, &said(signal)),
        Output::Blind(viewer, reason) => live::failed(viewer, &reason),
        Output::Warning(warning) => log::warning(&warning),
        Output::Fetch(..) | Output::Connect(..) | Output::Say(..) | Output::Hang(_) | Output::Save => {}
    }
}

fn lost(failure: RequestFailure) -> Lost {
    match failure {
        RequestFailure::Unreachable => Lost::Unreachable,
        RequestFailure::TooSlow => Lost::TooSlow,
        RequestFailure::TooBig => Lost::TooBig,
    }
}

fn asked(Request { url, headers, body }: Request) -> network::Request {
    let headers = headers.into_iter().map(|(name, value)| Header { name, value }).collect();
    network::Request { method: network::Method::Post, url, headers, body }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

extension!(Wyze, "manifest.json");
