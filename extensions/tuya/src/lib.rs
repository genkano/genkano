//! Les appareils d'un compte Smart Life ou Tuya Smart.
//!
//! Tout ce qui comprend Tuya est dans `crates/tuya`, sans réseau ni WebAssembly : la
//! connexion au compte, le chiffrement et les appareils. Ce fichier le relie à la maison.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use genkano_kit::account::Stage;
use genkano_kit::provider::{self, Availability, Report};
use genkano_kit::{
    Answer, Event, Extension, Header, Order, RequestFailure, SignIn, SocketData, StateChange, account, cards,
    extension, log, network, save, saved, sockets, wake_in,
};
use genkano_model::DeviceId;
use genkano_tuya::{Account, Action, Link, Lost, Output, Reply, Request, Step};

/// Une ligne de carte a cent caractères au plus.
const MAX_NAMES: usize = 90;

struct Tuya {
    account: Account,
    /// Le numéro que donne l'hôte, et celui du compte.
    asked: BTreeMap<u32, u64>,
    /// La connexion ouverte avec le service.
    socket: Option<u32>,
    /// La personne qui relie le compte en ce moment.
    linking: Option<u64>,
}

impl Extension for Tuya {
    fn start() -> Result<Self, String> {
        let mut tuya = Self { account: Account::new(&saved()), asked: BTreeMap::new(), socket: None, linking: None };
        let actions = tuya.account.start(now_ms());
        tuya.follow(actions);
        Ok(tuya)
    }

    fn handle(&mut self, event: Event) {
        let now_ms = now_ms();
        let actions = match event {
            Event::Answered(Answer { request, response }) => {
                let Some(number) = self.asked.remove(&request) else { return };
                let reply = response.map(|response| Reply { status: response.status, body: response.body });
                self.account.answered(number, reply.map_err(lost), now_ms)
            }
            Event::SocketOpened(socket) if self.socket == Some(socket) => self.account.opened(now_ms),
            Event::SocketData(SocketData { socket, data }) if self.socket == Some(socket) => {
                self.account.received(&data, now_ms)
            }
            Event::SocketClosed(socket) if self.socket == Some(socket) => {
                self.socket = None;
                self.account.closed(now_ms)
            }
            Event::Linking(SignIn { id, fields }) => {
                self.linking = Some(id);
                let fields = fields.into_iter().map(|field| (field.id, field.value)).collect();
                self.account.link_with(&fields, now_ms)
            }
            Event::LinkingStopped(id) if self.linking == Some(id) => {
                self.linking = None;
                self.account.cancelled();
                return;
            }
            Event::Ordered(Order { id, device, command }) => match (DeviceId::new(device), command.try_into()) {
                (Ok(device), Ok(command)) => self.account.command(id, &device, command, now_ms),
                _ => vec![Action::House(Output::Failed(id, "la commande est illisible".into()))],
            },
            Event::Timer => self.account.timer(now_ms),
            _ => return,
        };
        self.follow(actions);
    }
}

impl Tuya {
    /// Fait ce que le compte demande. Une demande refusée par l'hôte lui revient aussitôt.
    fn follow(&mut self, actions: Vec<Action>) {
        let now_ms = now_ms();
        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            match action {
                Action::Fetch(number, request) => match network::fetch(&asked(request)) {
                    Ok(request) => drop(self.asked.insert(request, number)),
                    Err(network::Refusal::TooMany) => {
                        actions.extend(self.account.answered(number, Err(Lost::Busy), now_ms));
                    }
                    Err(refusal) => {
                        log::warning(&format!("demande refusée : {refusal:?}"));
                        actions.extend(self.account.answered(number, Err(Lost::Forbidden), now_ms));
                    }
                },
                Action::Open { host, port, authority } => {
                    self.hang();
                    match sockets::open(&host, port, None, &Vec::from_iter(authority)) {
                        Ok(socket) => self.socket = Some(socket),
                        Err(refusal) => {
                            log::warning(&format!("connexion refusée vers {host}:{port} : {refusal:?}"));
                            actions.extend(self.account.closed(now_ms));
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
                Action::Step(step) => {
                    let Some(id) = self.linking else { continue };
                    let stage = match step {
                        Step::Scan(text) => Stage::Scan(text),
                        Step::Done => Stage::Done,
                        Step::Failed(reason) => Stage::Failed(reason),
                    };
                    if !matches!(stage, Stage::Scan(_)) {
                        self.linking = None;
                    }
                    account::step(id, &stage);
                }
                Action::Expired => {
                    log::warning("le compte Tuya est à relier de nouveau");
                    account::expired();
                }
                Action::Save => {
                    if !save(&self.account.saved()) {
                        log::error("mémoire pleine : le compte sera à relier de nouveau au redémarrage");
                    }
                }
                Action::House(output) => tell(output),
            }
        }
        if let Some(link) = self.account.link() {
            show(link);
        }
        if let Some(at_ms) = self.account.wake_ms() {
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

fn asked(Request { post, url, headers, body }: Request) -> network::Request {
    let method = if post { network::Method::Post } else { network::Method::Get };
    let headers = headers.into_iter().map(|(name, value)| Header { name, value }).collect();
    network::Request { method, url, headers, body }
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

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

extension!(Tuya, "manifest.json");
