//! Les aspirateurs d'un compte eufy.
//!
//! Tout ce qui comprend eufy est dans `crates/eufy`, sans réseau ni WebAssembly : la
//! connexion au compte, le courtier et les aspirateurs. Ce fichier le relie à la maison.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use genkano_eufy::{Action, Door, Driver, Link, Lost, Output, Reply, Request};
use genkano_kit::account::Stage;
use genkano_kit::provider::{self, Availability, Report};
use genkano_kit::{
    Answer, Event, Extension, Header, Order, RequestFailure, SignIn, SocketData, StateChange, account, cards,
    extension, log, network, save, saved, sockets, wake_in,
};
use genkano_model::DeviceId;

struct Eufy {
    driver: Driver,
    /// Le numéro que donne l'hôte, et celui du compte.
    asked: BTreeMap<u32, u64>,
    /// La connexion ouverte avec le service.
    socket: Option<u32>,
    /// La personne qui relie le compte en ce moment.
    linking: Option<u64>,
}

impl Extension for Eufy {
    fn start() -> Result<Self, String> {
        let mut eufy = Self { driver: Driver::new(&saved()), asked: BTreeMap::new(), socket: None, linking: None };
        let actions = eufy.driver.start(now_ms());
        eufy.follow(actions);
        Ok(eufy)
    }

    fn handle(&mut self, event: Event) {
        let now_ms = now_ms();
        let actions = match event {
            Event::Answered(Answer { request, response }) => {
                let Some(number) = self.asked.remove(&request) else { return };
                let reply = response.map(|response| Reply { status: response.status, body: response.body });
                self.driver.answered(number, reply.map_err(|_: RequestFailure| Lost), now_ms)
            }
            Event::SocketOpened(socket) if self.socket == Some(socket) => self.driver.opened(now_ms),
            Event::SocketData(SocketData { socket, data }) if self.socket == Some(socket) => {
                self.driver.received(&data, now_ms)
            }
            Event::SocketClosed(socket) if self.socket == Some(socket) => {
                self.socket = None;
                self.driver.closed(now_ms)
            }
            Event::Linking(SignIn { id, fields }) => {
                self.linking = Some(id);
                let written = |id: &str| fields.iter().find(|field| field.id == id).map_or("", |field| &field.value);
                self.driver.link_with(written("email"), written("password"))
            }
            Event::LinkingStopped(id) if self.linking == Some(id) => {
                self.linking = None;
                self.driver.cancelled();
                return;
            }
            Event::Ordered(Order { id, device, command }) => match (DeviceId::new(device), command.try_into()) {
                (Ok(device), Ok(command)) => self.driver.command(id, &device, command, now_ms),
                _ => vec![Action::House(Output::Failed(id, "la commande est illisible".into()))],
            },
            Event::Timer => self.driver.timer(now_ms),
            _ => return,
        };
        self.follow(actions);
    }
}

impl Eufy {
    /// Fait ce que le compte demande. Une demande refusée par l'hôte lui revient aussitôt.
    fn follow(&mut self, actions: Vec<Action>) {
        let now_ms = now_ms();
        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            match action {
                Action::Fetch(number, request) => match network::fetch(&asked(request)) {
                    Ok(request) => drop(self.asked.insert(request, number)),
                    Err(refusal) => {
                        log::warning(&format!("demande refusée : {refusal:?}"));
                        actions.extend(self.driver.answered(number, Err(Lost), now_ms));
                    }
                },
                Action::Open(Door { host, port, certificates, key, authorities }) => {
                    self.hang();
                    let identity = sockets::Identity { certificates, key };
                    match sockets::open(&host, port, Some(&identity), &authorities) {
                        Ok(socket) => self.socket = Some(socket),
                        Err(refusal) => {
                            log::warning(&format!("connexion refusée vers {host}:{port} : {refusal:?}"));
                            actions.extend(self.driver.closed(now_ms));
                        }
                    }
                }
                Action::Send(bytes) => {
                    // Une connexion coupée s'annonce d'elle-même.
                    if let Some(socket) = self.socket
                        && let Err(refusal) = sockets::send(socket, &bytes)
                        && refusal != sockets::Refusal::Invalid
                    {
                        log::warning(&format!("message non envoyé : {refusal:?}"));
                    }
                }
                Action::Close => self.hang(),
                Action::Linked(result) => {
                    let Some(id) = self.linking.take() else { continue };
                    account::step(id, &result.map_or_else(|reason| Stage::Failed(reason.into()), |()| Stage::Done));
                }
                Action::Expired => {
                    log::warning("le compte eufy est à relier de nouveau");
                    account::expired();
                }
                Action::Save => {
                    if !save(&self.driver.saved()) {
                        log::error("mémoire pleine : le compte sera à relier de nouveau au redémarrage");
                    }
                }
                Action::House(output) => tell(output),
            }
        }
        if let Some(link) = self.driver.link() {
            show(link);
        }
        if let Some(at_ms) = self.driver.wake_ms() {
            let seconds = at_ms.saturating_sub(now_ms).div_ceil(1000);
            wake_in(u32::try_from(seconds).unwrap_or(u32::MAX));
        }
    }

    fn hang(&mut self) {
        if let Some(socket) = self.socket.take() {
            sockets::close(socket);
        }
    }
}

fn asked(Request { url, headers, body }: Request) -> network::Request {
    let method = if body.is_some() { network::Method::Post } else { network::Method::Get };
    let headers = headers.into_iter().map(|(name, value)| Header { name: name.to_owned(), value }).collect();
    network::Request { method, url, headers, body: body.unwrap_or_default() }
}

/// Montre où en est la liaison : sans cela, une panne ne se lirait que dans le journal.
fn show(Link { state, trouble, devices }: Link) {
    let state = cards::Line { important: trouble, ..cards::line("État", &state) };
    let lines = vec![state, cards::line("Aspirateurs", &devices.to_string())];
    let card = cards::Card { id: "link".into(), title: "Liaison avec eufy".into(), lines, buttons: Vec::new() };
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
        // Le compte s'en est déjà chargé.
        Output::Fetch(..) | Output::Renew | Output::Subscribe(_) | Output::Publish(..) | Output::Save => {}
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

extension!(Eufy, "manifest.json");
