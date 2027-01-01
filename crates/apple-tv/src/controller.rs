use std::collections::BTreeMap;

use genkano_link::local::{self, ANNOUNCED, Card, Line, Output, Peer, Retry};
use genkano_link::{Health, Network, Node, Progress, Request, RequestError, ShownCode};
use genkano_model::{Capability, Command, Device, DeviceId, Percent, State};
use serde::{Deserialize, Serialize};

use crate::frame::{Kind, Wire};
use crate::message::{self, Controls, Heard, Key};
use crate::opack::{Value, map};
use crate::pairing::{Credentials, Refusal, Setup, SetupStep, Verify, VerifyStep};

/// Le temps laissé à l'Apple TV pour répondre.
const ANSWER_MS: u64 = 10_000;
/// Un code oublié à l'écran n'y reste pas toujours.
const SHOWN_MS: u64 = 5 * 60_000;
/// Entre deux questions, et quand un changement est attendu.
const POLL_MS: u64 = 30_000;
const SOON_MS: u64 = 1_000;
/// Après une commande, le temps où un changement est attendu.
const CHANGING_MS: u64 = 10_000;
/// Les cartes que l'hôte accepte d'une extension.
const MAX_CARDS: usize = 6;

/// Suit des Apple TV.
#[derive(Default)]
pub struct Controller {
    memories: BTreeMap<String, Memory>,
    players: BTreeMap<String, Player>,
    /// Ce qui a déjà été annoncé.
    told: Told,
}

/// Ce qui survit à un redémarrage.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    /// Absent si aucun code n'a encore été accepté.
    credentials: Option<Credentials>,
    model: Option<String>,
    /// Elle a déjà réglé le son. Cela dépend de ce qui le joue.
    volume: bool,
}

#[derive(Default)]
struct Told {
    memories: BTreeMap<String, Memory>,
    devices: Option<Vec<Device>>,
    nodes: Option<Vec<Node>>,
    cards: Vec<Card>,
}

/// Une Apple TV.
#[derive(Default)]
struct Player {
    name: String,
    stage: Stage,
    retry: Retry,
    /// Le dernier essai de connexion a échoué.
    silent: bool,
    heard_ms: Option<u64>,
    /// Une demande de code qui attend l'appareil.
    ask: Option<u64>,
    wire: Wire,
    /// Le numéro du dernier message.
    number: u64,
    waiting: BTreeMap<u64, (Matter, u64)>,
    /// Elle répond quand on lui demande si elle est en veille.
    speaks: bool,
    /// Les dernières valeurs connues.
    values: BTreeMap<Capability, State>,
    controls: Controls,
    poll_ms: u64,
    /// Un changement est attendu jusqu'à ce moment.
    changing_ms: u64,
}

#[derive(Default)]
enum Stage {
    /// Un code est nécessaire, et aucun n'est demandé.
    #[default]
    Unpaired,
    /// La connexion s'ouvre pour demander un code.
    Calling,
    Pairing {
        setup: Setup,
        until_ms: u64,
    },
    Opening,
    Waiting {
        until_ms: u64,
    },
    Verifying {
        verify: Verify,
        until_ms: u64,
    },
    /// La connexion est chiffrée, et la télécommande s'annonce.
    Starting,
    Open,
}

/// Ce qu'une réponse de l'appareil concerne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Matter {
    Hello,
    Touch,
    Session,
    Remote,
    Attention,
    Volume,
    Key,
    Power(u64, bool),
    Playing(u64, bool),
    SetVolume(u64),
}

fn line(peer: &str) -> Line {
    Line { peer: peer.to_owned(), port: ANNOUNCED }
}

fn device(peer: &str) -> Option<DeviceId> {
    DeviceId::new(peer).ok()
}

/// Le nom de vente d'un modèle.
fn product(model: &str) -> &'static str {
    match model {
        "AppleTV5,3" => "Apple TV HD",
        "AppleTV6,2" | "AppleTV11,1" | "AppleTV14,1" => "Apple TV 4K",
        _ => "Apple TV",
    }
}

impl Player {
    fn progress(&self) -> Progress {
        match &self.stage {
            Stage::Unpaired | Stage::Pairing { setup: Setup::Shown { .. }, .. } => Progress::NeedsCode,
            Stage::Calling | Stage::Pairing { .. } => Progress::Joining,
            _ => Progress::Ready,
        }
    }

    fn answer(&mut self, result: Result<(), RequestError>) -> Option<Output> {
        self.ask.take().map(|ask| Output::Answer(ask, result))
    }

    /// Demande un code à l'écran de l'appareil.
    fn call(&mut self, peer: &str) -> Output {
        self.stage = Stage::Calling;
        Output::Open(line(peer))
    }

    fn write(&mut self, peer: &str, kind: Kind, value: &Value) -> Output {
        Output::Send(line(peer), self.wire.write(kind, value))
    }

    fn request(&mut self, peer: &str, matter: Matter, name: &str, content: Value, now_ms: u64) -> Output {
        self.number += 1;
        self.waiting.insert(self.number, (matter, now_ms + ANSWER_MS));
        self.write(peer, Kind::MESSAGE, &message::request(name, self.number, content))
    }

    /// Appuie sur une touche, puis la relâche.
    fn press(&mut self, peer: &str, key: Key, now_ms: u64) -> Vec<Output> {
        [true, false].map(|down| self.request(peer, Matter::Key, "_hidC", message::key(key, down), now_ms)).into()
    }

    /// Demande ce qui a pu changer.
    fn poll(&mut self, peer: &str, now_ms: u64) -> Vec<Output> {
        let soon = self.changing_ms > now_ms;
        self.poll_ms = now_ms + if soon { SOON_MS } else { POLL_MS };
        let mut out = Vec::new();
        let asked = |player: &Self, matter| player.waiting.values().any(|(known, _)| *known == matter);
        if self.speaks && !asked(self, Matter::Attention) {
            out.push(self.request(peer, Matter::Attention, "FetchAttentionState", map([]), now_ms));
        }
        if self.controls.volume() && !asked(self, Matter::Volume) {
            out.push(self.request(peer, Matter::Volume, "_mcc", map([("_mcc", 5.into())]), now_ms));
        }
        out
    }

    /// Un changement va suivre une commande.
    fn expect(&mut self, now_ms: u64) {
        self.changing_ms = now_ms + CHANGING_MS;
        self.poll_ms = now_ms + SOON_MS;
    }

    fn on(&self) -> Option<bool> {
        if let Some(State::Power(on)) = self.values.get(&Capability::Power) { Some(*on) } else { None }
    }

    fn playing(&self) -> bool {
        self.values.get(&Capability::Playing) == Some(&State::Playing(true))
    }

    /// Retient une valeur, et la donne à la maison si l'appareil y est joignable.
    /// Une valeur déjà connue ne se répète qu'après une commande, qu'elle confirme
    /// peut-être.
    fn state(&mut self, peer: &str, state: State, now_ms: u64) -> Option<Output> {
        let news = self.values.insert(state.capability(), state) != Some(state) || now_ms < self.changing_ms;
        let open = matches!(self.stage, Stage::Open);
        device(peer).filter(|_| open && news).map(|device| Output::State(device, state))
    }

    /// Présente Genkano comme une télécommande.
    fn hello(&mut self, peer: &str, credentials: &Credentials, now_ms: u64) -> Output {
        let id: String = credentials.id.chars().filter(|c| *c != '-').take(12).collect();
        let pairs: Vec<_> = (0..6).filter_map(|at| id.get(2 * at..2 * at + 2)).collect();
        let content = map([
            ("_bf", 0.into()),
            ("_cf", 512.into()),
            ("_clFl", 128.into()),
            // Sans cet identifiant, l'appareil n'annonce pas ses mises en veille.
            ("_i", id.as_str().into()),
            ("_idsID", credentials.id.as_bytes().to_vec().into()),
            ("_pubID", pairs.join(":").to_uppercase().as_str().into()),
            ("_sf", 256.into()),
            ("_sv", "170.18".into()),
            ("model", "iPhone10,6".into()),
            ("name", "Genkano".into()),
        ]);
        self.request(peer, Matter::Hello, "_systemInfo", content, now_ms)
    }

    /// La réponse à une demande, ou `None` si l'appareil la refuse. Rend `Err` si
    /// la connexion ne peut pas servir.
    fn answered(
        &mut self,
        peer: &str,
        matter: Matter,
        reply: Option<&Value>,
        now_ms: u64,
    ) -> Result<Vec<Output>, &'static str> {
        let mut out = Vec::new();
        match matter {
            Matter::Hello => {
                reply.ok_or("l'Apple TV refuse la télécommande")?;
                let size = || Value::Float(1000.0);
                let content = map([("_height", size()), ("_tFl", 0.into()), ("_width", size())]);
                out.push(self.request(peer, Matter::Touch, "_touchStart", content, now_ms));
            }
            Matter::Touch => {
                let content =
                    map([("_srvT", "com.apple.tvremoteservices".into()), ("_sid", (now_ms & 0xffff_ffff).into())]);
                out.push(self.request(peer, Matter::Session, "_sessionStart", content, now_ms));
            }
            Matter::Session => {
                reply.ok_or("l'Apple TV refuse la télécommande")?;
                let content = map([("ProtocolVersionKey", "1.2".into())]);
                out.push(self.request(peer, Matter::Remote, "TVRCSessionStart", content, now_ms));
            }
            Matter::Remote => {
                for event in ["_iMC", "SystemStatus", "TVSystemStatus"] {
                    self.number += 1;
                    out.push(self.write(peer, Kind::MESSAGE, &message::interest(event, self.number)));
                }
                self.speaks = true;
                out.extend(self.poll(peer, now_ms));
            }
            Matter::Attention => {
                let awake = reply.and_then(message::awake);
                // Une ancienne Apple TV ne répond pas à cette question.
                self.speaks = awake.is_some();
                if matches!(self.stage, Stage::Starting) {
                    self.stage = Stage::Open;
                    self.silent = false;
                    self.retry = Retry::default();
                    self.poll_ms = now_ms + SOON_MS;
                    let known: Vec<_> = std::mem::take(&mut self.values).into_values().collect();
                    out.extend(device(peer).map(|device| Output::Available(device, true)));
                    out.extend(known.into_iter().filter_map(|state| self.state(peer, state, now_ms)));
                }
                out.extend(awake.and_then(|awake| self.state(peer, State::Power(awake), now_ms)));
            }
            Matter::Volume => {
                let level = reply.and_then(|reply| reply.get("_vol")?.number()).map(|level| level * 100.0);
                let level = level.filter(|level| (0.0..=100.0).contains(level));
                let level = level.and_then(|level| Percent::new(level.round() as u8).ok());
                out.extend(level.and_then(|level| self.state(peer, State::Volume(level), now_ms)));
            }
            Matter::Key => {}
            Matter::Power(order, on) => match reply {
                // Sans autre moyen de savoir, sa réponse vaut confirmation.
                Some(_) if !self.speaks => out.extend(self.state(peer, State::Power(on), now_ms)),
                Some(_) => {}
                None => out.push(Output::Failed(order, "l'Apple TV a refusé la commande".into())),
            },
            Matter::Playing(order, playing) => match reply {
                Some(_) => out.extend(self.state(peer, State::Playing(playing), now_ms)),
                None => {
                    let reason = if playing { "l'Apple TV n'a rien à lire" } else { "l'Apple TV a refusé la pause" };
                    out.push(Output::Failed(order, reason.into()));
                }
            },
            Matter::SetVolume(order) => match reply {
                Some(_) => out.extend(self.poll(peer, now_ms)),
                None => out.push(Output::Failed(order, "l'Apple TV ne règle pas le son en ce moment".into())),
            },
        }
        Ok(out)
    }

    /// Le moment où il faut s'occuper de cet appareil.
    fn wake_ms(&self) -> Option<u64> {
        match self.stage {
            Stage::Unpaired | Stage::Calling | Stage::Opening => None,
            Stage::Waiting { until_ms } | Stage::Pairing { until_ms, .. } | Stage::Verifying { until_ms, .. } => {
                Some(until_ms)
            }
            Stage::Starting | Stage::Open => {
                let late = self.waiting.values().map(|(_, until_ms)| *until_ms);
                let poll = matches!(self.stage, Stage::Open).then_some(self.poll_ms);
                late.chain(poll).min()
            }
        }
    }
}

impl Controller {
    /// Reprend avec ce que rend [`saved`](local::Controller::saved).
    pub fn new(saved: &[u8]) -> Self {
        let memories: BTreeMap<String, Memory> = serde_json::from_slice(saved).unwrap_or_default();
        Self { told: Told { memories: memories.clone(), ..Told::default() }, memories, ..Self::default() }
    }

    /// Annonce ce qui a changé, autour de ce qui vient de se passer : une valeur
    /// suit toujours l'appareil qu'elle décrit.
    fn finish(&mut self, rest: Vec<Output>) -> Vec<Output> {
        let mut out = Vec::new();
        if self.told.memories != self.memories {
            self.told.memories.clone_from(&self.memories);
            out.push(Output::Save);
        }
        let ready = self.players.iter().filter(|(_, player)| player.progress() == Progress::Ready);
        let devices = ready.filter_map(|(peer, player)| {
            let volume = self.memories.get(peer).is_some_and(|memory| memory.volume);
            let volume = volume.then_some(Capability::Volume);
            Some(Device {
                id: device(peer)?,
                name: player.name.clone(),
                placement: None,
                capabilities: [Capability::Power, Capability::Playing].into_iter().chain(volume).collect(),
                thermostat: None,
                actions: Default::default(),
            })
        });
        let devices = Some(devices.collect());
        if self.told.devices != devices {
            self.told.devices.clone_from(&devices);
            out.extend(devices.map(Output::Devices));
        }
        let node = |(peer, player): (&String, &Player)| {
            let progress = player.progress();
            let model = self.memories.get(peer).and_then(|memory| memory.model.as_deref());
            Node {
                address: peer.clone(),
                name: player.name.clone(),
                product: model.map(|model| product(model).into()),
                progress,
                devices: device(peer).into_iter().filter(|_| progress == Progress::Ready).collect(),
                health: Health {
                    silent: player.silent,
                    last_heard_ms: player.heard_ms.filter(|_| player.silent),
                    ..Health::default()
                },
                calls: Vec::new(),
            }
        };
        let nodes = Some(self.players.iter().map(node).collect());
        if self.told.nodes != nodes {
            self.told.nodes.clone_from(&nodes);
            out.extend(nodes.map(|nodes| {
                Output::Network(Network { open_until_ms: None, availability: true, bluetooth: false, nodes })
            }));
        }
        out.extend(rest);
        let card = |(peer, player): (&String, &Player)| Card {
            id: peer.clone(),
            title: player.name.clone(),
            lines: vec![("Apple TV".into(), if player.playing() { "En lecture" } else { "Allumée" }.into())],
            buttons: vec![("home", "Accueil"), ("back", "Retour"), ("play", "Lecture ou pause")],
        };
        let shown =
            |(_, player): &(&String, &Player)| matches!(player.stage, Stage::Open) && player.on() != Some(false);
        let cards: Vec<_> = self.players.iter().filter(shown).map(card).take(MAX_CARDS).collect();
        if self.told.cards != cards {
            self.told.cards.clone_from(&cards);
            out.push(Output::Cards(cards));
        }
        out
    }

    /// L'appareil ne connaît pas, ou plus, Genkano. Il faudra un code.
    fn unpair(&mut self, peer: &str, error: RequestError, reason: Option<&str>) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        let mut out = vec![Output::Close(line(peer))];
        out.extend(reason.map(|reason| Output::Warning(format!("{} : {reason}", player.name))));
        out.extend(player.answer(Err(error)));
        player.stage = Stage::Unpaired;
        player.silent = matches!(error, RequestError::Offline);
        if let Some(memory) = self.memories.get_mut(peer) {
            memory.credentials = None;
        }
        out
    }

    /// La connexion s'est coupée, ou ne s'est pas ouverte.
    fn lose(&mut self, peer: &str, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        let mut out = vec![Output::Close(line(peer))];
        for (matter, _) in std::mem::take(&mut player.waiting).into_values() {
            if let Matter::Power(order, _) | Matter::Playing(order, _) | Matter::SetVolume(order) = matter {
                out.push(Output::Failed(order, "l'Apple TV ne répond plus".into()));
            }
        }
        player.stage = Stage::Waiting { until_ms: player.retry.next(now_ms) };
        player.silent = true;
        (player.values, player.controls) = (BTreeMap::new(), Controls::default());
        out.extend(device(peer).map(|device| Output::Available(device, false)));
        out
    }

    /// Une étape de l'association.
    fn pairing(&mut self, peer: &str, setup: Setup, value: &Value, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        match setup.heard(value) {
            Ok(SetupStep::Shown(setup)) => {
                player.stage = Stage::Pairing { setup, until_ms: now_ms + SHOWN_MS };
                player.silent = false;
                player.answer(Ok(())).into_iter().collect()
            }
            Ok(SetupStep::Next(setup, value)) => {
                player.stage = Stage::Pairing { setup, until_ms: now_ms + ANSWER_MS };
                vec![player.write(peer, Kind::SETUP_NEXT, &value)]
            }
            Ok(SetupStep::Joined(credentials, model)) => {
                player.stage = Stage::Opening;
                player.retry = Retry::default();
                let memory = self.memories.entry(peer.to_owned()).or_default();
                memory.credentials = Some(credentials);
                memory.model = model;
                // La télécommande demande une nouvelle connexion.
                let mut out = vec![Output::Close(line(peer)), Output::Open(line(peer))];
                out.extend(player.answer(Ok(())));
                out
            }
            Err(Refusal::WrongCode) => {
                let answer = player.answer(Err(RequestError::InvalidCode));
                let again = player.call(peer);
                answer.into_iter().chain([Output::Close(line(peer)), again]).collect()
            }
            Err(Refusal::Refused(number)) => {
                let reason = format!("l'Apple TV refuse l'association (erreur {number})");
                self.unpair(peer, RequestError::Refused, Some(&reason))
            }
            Err(Refusal::Stranger | Refusal::Nonsense) => {
                self.unpair(peer, RequestError::Refused, Some("la réponse n'est pas celle d'une Apple TV"))
            }
        }
    }

    /// Une étape de la reconnaissance.
    fn verifying(&mut self, peer: &str, verify: Verify, value: &Value, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        let known = self.memories.get(peer).and_then(|memory| memory.credentials.as_ref());
        let Some(known) = known else { return self.unpair(peer, RequestError::Refused, None) };
        match verify.heard(value, known) {
            Ok(VerifyStep::Next(verify, value)) => {
                player.stage = Stage::Verifying { verify, until_ms: now_ms + ANSWER_MS };
                vec![player.write(peer, Kind::VERIFY_NEXT, &value)]
            }
            Ok(VerifyStep::Open(keys)) => {
                player.stage = Stage::Starting;
                player.waiting.clear();
                player.number = 0;
                player.wire.encrypt(keys);
                vec![player.hello(peer, known, now_ms)]
            }
            Err(Refusal::WrongCode) => {
                let reason = "l'Apple TV ne reconnaît plus Genkano, un code est nécessaire";
                self.unpair(peer, RequestError::Refused, Some(reason))
            }
            Err(Refusal::Stranger) => {
                let reason = "un autre appareil répond à cette adresse, un code est nécessaire";
                self.unpair(peer, RequestError::Refused, Some(reason))
            }
            // Elle est occupée, ou parle mal : un autre essai suivra.
            Err(Refusal::Refused(_) | Refusal::Nonsense) => self.lose(peer, now_ms),
        }
    }

    fn message(&mut self, peer: &str, value: &Value, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        match message::heard(value) {
            Heard::Reply(number, reply) => {
                let Some((matter, _)) = player.waiting.remove(&number) else { return Vec::new() };
                self.answered(peer, matter, reply.as_ref(), now_ms)
            }
            Heard::Awake(awake) => player.state(peer, State::Power(awake), now_ms).into_iter().collect(),
            Heard::Controls(controls) => {
                player.controls = controls;
                let mut out = Vec::new();
                out.extend(controls.playing().and_then(|playing| player.state(peer, State::Playing(playing), now_ms)));
                if controls.volume() {
                    self.memories.entry(peer.to_owned()).or_default().volume = true;
                    out.extend(player.poll(peer, now_ms));
                }
                out
            }
            Heard::Nothing => Vec::new(),
        }
    }

    fn answered(&mut self, peer: &str, matter: Matter, reply: Option<&Value>, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        match player.answered(peer, matter, reply, now_ms) {
            Ok(out) => out,
            Err(reason) => {
                let warning = Output::Warning(format!("{} : {reason}", player.name));
                [warning].into_iter().chain(self.lose(peer, now_ms)).collect()
            }
        }
    }

    /// Un administrateur donne le code affiché, ou en demande un nouveau.
    fn pair(&mut self, ask: u64, peer: &str, code: Option<&ShownCode>, now_ms: u64) -> Vec<Output> {
        let refused = |error| vec![Output::Answer(ask, Err(error))];
        let Some(player) = self.players.get_mut(peer) else { return refused(RequestError::UnknownNode) };
        // Une seule demande à la fois : la nouvelle remplace l'ancienne.
        let mut out: Vec<_> = player.answer(Err(RequestError::Refused)).into_iter().collect();
        match (&player.stage, code) {
            (Stage::Pairing { setup: setup @ Setup::Shown { .. }, .. }, Some(code)) => {
                let Some((setup, value)) = setup.code(code.as_str()) else {
                    out.extend(refused(RequestError::Refused));
                    return out;
                };
                player.ask = Some(ask);
                player.stage = Stage::Pairing { setup, until_ms: now_ms + ANSWER_MS };
                out.push(player.write(peer, Kind::SETUP_NEXT, &value));
            }
            (Stage::Unpaired | Stage::Calling | Stage::Pairing { .. }, code) => {
                if code.is_some() {
                    // Ce code n'est plus valable : l'appareil en montre un autre.
                    out.extend(refused(RequestError::InvalidCode));
                } else {
                    player.ask = Some(ask);
                }
                out.extend([Output::Close(line(peer)), player.call(peer)]);
            }
            _ => out.extend(refused(RequestError::Refused)),
        }
        out
    }
}

impl local::Controller for Controller {
    fn peers(&mut self, peers: Vec<Peer>, _now_ms: u64) -> Vec<Output> {
        let kept = |id: &String| peers.iter().any(|peer| peer.id == *id);
        self.players.retain(|id, _| kept(id));
        self.memories.retain(|id, _| kept(id));
        let mut out = vec![Output::Online(true)];
        for Peer { id, name } in peers {
            let player = self.players.entry(id.clone()).or_insert_with(|| {
                let mut player = Player::default();
                match self.memories.get(&id) {
                    Some(Memory { credentials: Some(_), .. }) => {
                        player.stage = Stage::Opening;
                        out.push(Output::Open(line(&id)));
                    }
                    // Un code ne s'affiche pas à chaque redémarrage de la maison.
                    Some(_) => {}
                    None => {
                        self.memories.insert(id.clone(), Memory::default());
                        out.push(player.call(&id));
                    }
                }
                player
            });
            player.name = name;
        }
        self.finish(out)
    }

    fn opened(&mut self, at: &Line, _certificate: &[u8], now_ms: u64) -> Vec<Output> {
        let peer = at.peer.as_str();
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        player.wire = Wire::default();
        player.heard_ms = Some(now_ms);
        let until_ms = now_ms + ANSWER_MS;
        let out = match player.stage {
            Stage::Calling => {
                let (setup, value) = Setup::start();
                player.stage = Stage::Pairing { setup, until_ms };
                vec![player.write(peer, Kind::SETUP_START, &value)]
            }
            Stage::Opening => match Verify::start() {
                Some((verify, value)) => {
                    player.stage = Stage::Verifying { verify, until_ms };
                    vec![player.write(peer, Kind::VERIFY_START, &value)]
                }
                None => self.lose(peer, now_ms),
            },
            _ => vec![Output::Close(at.clone())],
        };
        self.finish(out)
    }

    fn closed(&mut self, at: &Line, now_ms: u64) -> Vec<Output> {
        let peer = at.peer.as_str();
        let Some(player) = self.players.get(peer) else { return Vec::new() };
        let out = match player.stage {
            Stage::Calling | Stage::Pairing { .. } => self.unpair(peer, RequestError::Offline, None),
            Stage::Opening | Stage::Verifying { .. } | Stage::Starting | Stage::Open => self.lose(peer, now_ms),
            Stage::Unpaired | Stage::Waiting { .. } => Vec::new(),
        };
        self.finish(out)
    }

    fn received(&mut self, at: &Line, data: &[u8], now_ms: u64) -> Vec<Output> {
        let peer = at.peer.as_str();
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        player.heard_ms = Some(now_ms);
        player.wire.push(data);
        let mut out = Vec::new();
        while let Some(player) = self.players.get_mut(peer) {
            // Ce qui suit la fin d'une connexion ne compte plus.
            let pairing = matches!(player.stage, Stage::Pairing { .. });
            if !pairing && !matches!(player.stage, Stage::Verifying { .. } | Stage::Starting | Stage::Open) {
                break;
            }
            let (kind, value) = match player.wire.next() {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(_) if pairing => {
                    let reason = "ce qui répond n'est pas une Apple TV";
                    out.extend(self.unpair(peer, RequestError::Refused, Some(reason)));
                    break;
                }
                Err(_) => {
                    out.extend(self.lose(peer, now_ms));
                    break;
                }
            };
            out.extend(match (std::mem::take(&mut player.stage), kind) {
                (Stage::Pairing { setup, .. }, Kind::SETUP_NEXT) => self.pairing(peer, setup, &value, now_ms),
                (Stage::Verifying { verify, .. }, Kind::VERIFY_NEXT) => self.verifying(peer, verify, &value, now_ms),
                (stage @ (Stage::Starting | Stage::Open), Kind::MESSAGE) => {
                    player.stage = stage;
                    self.message(peer, &value, now_ms)
                }
                (stage, _) => {
                    player.stage = stage;
                    Vec::new()
                }
            });
        }
        self.finish(out)
    }

    fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Failed(order, reason.into())];
        let peer = device.as_str();
        let Some(player) = self.players.get_mut(peer) else { return failed("l'Apple TV est inconnue") };
        if !matches!(player.stage, Stage::Open) {
            return failed("l'Apple TV n'est pas joignable");
        }
        let expected = command.target_state();
        player.expect(now_ms);
        let mut out = vec![Output::Sent(order, expected)];
        match command {
            Command::SetPower(on) if player.on() == Some(on) => out.extend(player.state(peer, expected, now_ms)),
            Command::SetPower(on) => {
                let key = message::key(if on { Key::Wake } else { Key::Sleep }, false);
                out.push(player.request(peer, Matter::Power(order, on), "_hidC", key, now_ms));
            }
            Command::SetPlaying(playing) if player.on() == Some(false) => {
                if playing {
                    return failed("l'Apple TV est en veille");
                }
                out.extend(player.state(peer, expected, now_ms));
            }
            Command::SetPlaying(playing) => {
                let content = map([("_mcc", if playing { 1 } else { 2 }.into())]);
                out.push(player.request(peer, Matter::Playing(order, playing), "_mcc", content, now_ms));
            }
            Command::SetVolume(level) if player.controls.volume() => {
                let content = map([("_mcc", 6.into()), ("_vol", (f64::from(level.get()) / 100.0).into())]);
                out.push(player.request(peer, Matter::SetVolume(order), "_mcc", content, now_ms));
            }
            Command::SetVolume(_) => return failed("l'Apple TV ne règle pas le son en ce moment"),
            _ => return failed("l'Apple TV ne sait pas exécuter la commande"),
        }
        self.finish(out)
    }

    fn request(&mut self, ask: u64, request: Request, now_ms: u64) -> Vec<Output> {
        let out = match request {
            Request::Pair { address, code } => self.pair(ask, &address, code.as_ref(), now_ms),
            _ => vec![Output::Answer(ask, Err(RequestError::Refused))],
        };
        self.finish(out)
    }

    fn tapped(&mut self, card: &str, button: &str) -> Vec<Output> {
        let key = match button {
            "home" => Key::Home,
            "back" => Key::Back,
            "play" => Key::PlayPause,
            _ => return Vec::new(),
        };
        let Some(player) = self.players.get_mut(card) else { return Vec::new() };
        // Le dernier message reçu donne l'heure : une réponse perdue se verra ensuite.
        let now_ms = player.heard_ms.unwrap_or_default().max(player.poll_ms.saturating_sub(SOON_MS));
        if matches!(player.stage, Stage::Open) { player.press(card, key, now_ms) } else { Vec::new() }
    }

    fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let peers: Vec<_> = self.players.keys().cloned().collect();
        for peer in &peers {
            let Some(player) = self.players.get_mut(peer) else { continue };
            if player.wake_ms().is_none_or(|at_ms| at_ms > now_ms) {
                continue;
            }
            match player.stage {
                Stage::Waiting { .. } => {
                    player.stage = Stage::Opening;
                    out.push(Output::Open(line(peer)));
                }
                Stage::Pairing { .. } => out.extend(self.unpair(peer, RequestError::NoAnswer, None)),
                Stage::Verifying { .. } => out.extend(self.lose(peer, now_ms)),
                Stage::Starting => {
                    let late = player.waiting.extract_if(.., |_, (_, until_ms)| *until_ms <= now_ms);
                    let late: Vec<_> = late.map(|(_, (matter, _))| matter).collect();
                    for matter in late {
                        out.extend(self.answered(peer, matter, None, now_ms));
                    }
                }
                Stage::Open if player.waiting.values().any(|(_, until_ms)| *until_ms <= now_ms) => {
                    out.extend(self.lose(peer, now_ms));
                }
                Stage::Open => out.extend(player.poll(peer, now_ms)),
                Stage::Unpaired | Stage::Calling | Stage::Opening => {}
            }
        }
        self.finish(out)
    }

    fn wake_ms(&self) -> Option<u64> {
        self.players.values().filter_map(Player::wake_ms).min()
    }

    fn saved(&self) -> Vec<u8> {
        serde_json::to_vec(&self.memories).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use genkano_link::local::Controller as _;

    use super::*;
    use crate::simulated::Apple;

    const ID: &str = "4";
    const CODE: &str = "1234";

    fn id() -> DeviceId {
        device(ID).unwrap()
    }

    fn states(outputs: &[Output]) -> Vec<State> {
        let state = |output: &Output| if let Output::State(_, state) = output { Some(*state) } else { None };
        outputs.iter().filter_map(state).collect()
    }

    fn progress(outputs: &[Output]) -> Option<Progress> {
        outputs.iter().rev().find_map(|output| match output {
            Output::Network(network) => network.nodes.first().map(|node| node.progress),
            _ => None,
        })
    }

    /// La maison et l'appareil, qui se parlent jusqu'au silence.
    struct House {
        controller: Controller,
        apple: Apple,
        now_ms: u64,
    }

    impl House {
        fn new(saved: &[u8], apple: Apple) -> (Self, Vec<Output>) {
            let mut house = Self { controller: Controller::new(saved), apple, now_ms: 1_000 };
            let out = house.controller.peers(vec![Peer { id: ID.into(), name: "Salon".into() }], house.now_ms);
            let out = house.exchange(out);
            (house, out)
        }

        /// Transmet tout, et rend ce qui s'est passé.
        fn exchange(&mut self, mut outputs: Vec<Output>) -> Vec<Output> {
            let mut all = Vec::new();
            while !outputs.is_empty() {
                let mut next = Vec::new();
                for output in &outputs {
                    self.now_ms += 1;
                    match output {
                        Output::Open(at) if self.apple.reachable => {
                            self.apple.opened();
                            next.extend(self.controller.opened(at, &[], self.now_ms));
                        }
                        Output::Open(at) => next.extend(self.controller.closed(at, self.now_ms)),
                        Output::Send(at, data) => {
                            let reply = self.apple.heard(data);
                            if !reply.is_empty() {
                                next.extend(self.controller.received(at, &reply, self.now_ms));
                            }
                        }
                        _ => {}
                    }
                }
                all.extend(std::mem::replace(&mut outputs, next));
            }
            all
        }

        fn pair(&mut self, ask: u64, code: Option<&str>) -> Vec<Output> {
            let code = code.map(|code| ShownCode::new(code).unwrap());
            let out = self.controller.request(ask, Request::Pair { address: ID.into(), code }, self.now_ms);
            self.exchange(out)
        }

        fn command(&mut self, command: Command) -> Vec<Output> {
            let out = self.controller.command(9, &id(), command, self.now_ms);
            self.exchange(out)
        }

        fn wait(&mut self) -> Vec<Output> {
            self.now_ms = self.now_ms.max(self.controller.wake_ms().unwrap());
            let out = self.controller.timer(self.now_ms);
            self.exchange(out)
        }

        fn told(&mut self, value: &Value) -> Vec<Output> {
            let data = self.apple.tell(value);
            let out = self.controller.received(&line(ID), &data, self.now_ms);
            self.exchange(out)
        }
    }

    fn joined() -> House {
        let (mut house, out) = House::new(b"", Apple::new(CODE));
        assert_eq!(progress(&out), Some(Progress::NeedsCode));
        assert!(out.contains(&Output::Devices(Vec::new())));
        let out = house.pair(7, Some(CODE));
        assert!(out.contains(&Output::Answer(7, Ok(()))) && out.contains(&Output::Save), "{out:?}");
        assert!(out.contains(&Output::Available(id(), true)));
        assert_eq!(progress(&out), Some(Progress::Ready));
        assert_eq!(states(&out), [State::Playing(false), State::Power(true)]);
        assert!(matches!(out.last(), Some(Output::Cards(cards)) if cards.len() == 1));
        house
    }

    #[test]
    fn a_code_joins_an_apple_tv_for_good() {
        let house = joined();
        let saved = house.controller.saved();
        // La même maison, redémarrée : aucun code.
        let (mut house, out) = House::new(&saved, house.apple);
        assert!(out.contains(&Output::Available(id(), true)) && !out.contains(&Output::Save));
        let node = |output: &Output| matches!(output, Output::Network(n) if n.nodes[0].product.as_deref() == Some("Apple TV 4K"));
        assert!(out.iter().any(node));
        // Un autre appareil à la même adresse, puis le même remis à zéro.
        let (_, out) = House::new(&saved, Apple::new(CODE));
        assert_eq!(progress(&out), Some(Progress::NeedsCode));
        house.apple.forget();
        let (_, out) = House::new(&saved, house.apple);
        assert_eq!(progress(&out), Some(Progress::NeedsCode));
        assert!(out.contains(&Output::Devices(Vec::new())));
        // Retirée, elle est oubliée.
        assert!(house.controller.peers(Vec::new(), 0).contains(&Output::Save));
        assert_eq!(house.controller.saved(), b"{}");
    }

    #[test]
    fn a_wrong_code_can_be_corrected() {
        let (mut house, _) = House::new(b"", Apple::new(CODE));
        let out = house.pair(7, Some("4321"));
        assert!(out.contains(&Output::Answer(7, Err(RequestError::InvalidCode))));
        assert_eq!(progress(&out), Some(Progress::NeedsCode));
        assert!(house.pair(8, Some(CODE)).contains(&Output::Answer(8, Ok(()))));

        // Éteinte pendant l'association, elle redonne un code quand on le demande.
        let (mut house, _) = House::new(b"", Apple::new(CODE));
        house.apple.reachable = false;
        assert!(house.pair(7, None).contains(&Output::Answer(7, Err(RequestError::Offline))));
        assert_eq!(house.controller.wake_ms(), None);
        // Un redémarrage n'affiche pas de code sans qu'on le demande.
        let (mut house, out) = House::new(&house.controller.saved(), Apple::new(CODE));
        assert!(!out.iter().any(|output| matches!(output, Output::Open(_))));
        assert!(house.pair(8, None).contains(&Output::Answer(8, Ok(()))));
        let ask = Request::Pair { address: "5".into(), code: None };
        let out = house.controller.request(1, ask, 0);
        assert_eq!(out, [Output::Answer(1, Err(RequestError::UnknownNode))]);
        // Un code laissé à l'écran s'efface.
        assert!(house.wait().contains(&Output::Close(line(ID))));
        assert_eq!(house.controller.wake_ms(), None);
    }

    #[test]
    fn it_sleeps_and_wakes() {
        let mut house = joined();
        let out = house.command(Command::SetPower(false));
        assert!(out.contains(&Output::Sent(9, State::Power(false))));
        assert_eq!(states(&out), []);
        assert!(!house.apple.awake);
        let out = house.wait();
        assert_eq!(states(&out), [State::Power(false)]);
        assert_eq!(out.last(), Some(&Output::Cards(Vec::new())));
        assert!(matches!(house.command(Command::SetPlaying(true))[..], [Output::Failed(9, _)]));
        house.command(Command::SetPower(true));
        // Cette fois, elle l'annonce d'elle-même.
        let event = map([("_i", "TVSystemStatus".into()), ("_t", 1.into()), ("_c", map([("state", 3.into())]))]);
        assert_eq!(states(&house.told(&event)), [State::Power(true)]);
        assert!(matches!(house.command(Command::SetLock(true))[..], [Output::Failed(9, _)]));
    }

    #[test]
    fn it_plays_and_sets_the_volume_when_it_can() {
        let mut house = joined();
        assert!(matches!(house.command(Command::SetPlaying(true)).last(), Some(Output::Failed(9, _))));
        let volume = Command::SetVolume(Percent::new(35).unwrap());
        assert!(matches!(house.command(volume)[..], [Output::Failed(9, _)]));

        let data = house.apple.plays(true, Some(0.2));
        let out = house.controller.received(&line(ID), &data, house.now_ms);
        let out = house.exchange(out);
        assert_eq!(states(&out), [State::Playing(true), State::Power(true), State::Volume(Percent::new(20).unwrap())]);
        let sets = |device: &Device| device.capabilities.contains(&Capability::Volume);
        assert!(matches!(&out[..2], [Output::Save, Output::Devices(all)] if sets(&all[0])), "{out:?}");
        let out = house.command(volume);
        assert!(states(&out).contains(&State::Volume(Percent::new(35).unwrap())), "{out:?}");
        assert_eq!(states(&house.command(Command::SetPlaying(false))), [State::Playing(false)]);
        // Un vieil appareil ne dit pas s'il est en veille.
        house.apple.speaks = false;
        house.wait();
        assert_eq!(states(&house.command(Command::SetPower(false))), [State::Power(false)]);
    }

    #[test]
    fn buttons_press_and_release() {
        let mut house = joined();
        for (button, code) in [("home", 7), ("back", 5), ("play", 14)] {
            let out = house.controller.tapped(ID, button);
            house.exchange(out);
            assert_eq!(std::mem::take(&mut house.apple.pressed), [(code, 1), (code, 2)]);
        }
        assert!(house.controller.tapped(ID, "autre").is_empty());
    }

    #[test]
    fn a_lost_apple_tv_is_tried_again() {
        let mut house = joined();
        // Débranchée, elle ne ferme pas sa connexion.
        house.apple.mute = true;
        house.wait();
        let out = house.command(Command::SetPlaying(true));
        assert_eq!(out, [Output::Sent(9, State::Playing(true)), out[1].clone()]);
        let out: Vec<_> = (0..12).flat_map(|_| house.wait()).collect();
        assert!(out.iter().any(|output| matches!(output, Output::Failed(9, _))), "{out:?}");
        assert!(out.contains(&Output::Available(id(), false)));
        house.apple.reachable = false;
        house.controller.closed(&line(ID), house.now_ms);
        assert!(house.wait().contains(&Output::Open(line(ID))));
        assert!(matches!(house.command(Command::SetPower(true))[..], [Output::Failed(9, _)]));
        house.apple.reachable = true;
        house.apple.mute = false;
        assert!(house.wait().contains(&Output::Available(id(), true)));
        // Une page web répond à sa place.
        let out = house.controller.received(&line(ID), &[0xff; 20], house.now_ms);
        assert!(out.contains(&Output::Available(id(), false)));
    }

    #[test]
    fn a_broken_memory_is_dropped() {
        let house = joined();
        let saved = String::from_utf8(house.controller.saved()).unwrap();
        let broken = saved.replacen("\"secret\":\"", "\"secret\":\"zz", 1);
        // Une mémoire abîmée demande un nouveau code, sans arrêter l'extension.
        assert!(Controller::new(broken.as_bytes()).memories.is_empty());
    }
}
