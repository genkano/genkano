use std::collections::{BTreeMap, VecDeque};

use genkano_link::local::{self, Card, Line, Output, Peer};
use genkano_link::{Health, Network, Node, Progress, Request, RequestError};
use genkano_model::{Capability, Command, Device, DeviceId, Percent, State};
use serde::{Deserialize, Serialize};

use crate::http::{self, Answer};
use crate::remote::{self, Key};
use crate::sound::{self, Ask};
use crate::status::{self, Status};
use crate::{REMOTE_PORT, SOUND_PORT, STATUS_PORT, socket};

/// Entre deux questions au téléviseur, et quand un changement est attendu.
const POLL_MS: u64 = 10_000;
const SOON_MS: u64 = 1_000;
/// Le temps laissé au téléviseur pour ouvrir une connexion ou répondre.
const ANSWER_MS: u64 = 15_000;
/// Le temps laissé à la personne pour accepter à l'écran.
const CONSENT_MS: u64 = 60_000;
/// Un téléviseur débranché ne ferme pas sa connexion.
const SILENCE_MS: u64 = 35_000;
/// L'hôte veut savoir en dix secondes si une commande est partie. Un téléviseur
/// qui se réveille en profite : le délai de confirmation commence ensuite.
const HOLD_MS: u64 = 8_000;
/// Un téléviseur met parfois une minute à démarrer.
const WAKING_MS: u64 = 60_000;
/// Réveillé par le réseau, il s'allume d'habitude seul.
const ALONE_MS: u64 = 3_000;
/// Ouvrir la télécommande allume certains modèles : l'état est relu avant d'appuyer.
const SETTLE_MS: u64 = 1_000;
const VOLUME_MS: u64 = 9_000;
/// Ce que pèsent une demande laissée sans réponse et une connexion refermée,
/// avant de croire que le téléviseur a oublié Genkano.
const UNANSWERED: u32 = 3;
const HUNG_UP: u32 = 1;
const FORGOTTEN: u32 = 9;
/// Les cartes que l'hôte accepte d'une extension.
const MAX_CARDS: usize = 6;

const UNREACHABLE: &str = "le téléviseur n'est pas joignable, il est peut-être éteint";

/// Suit des téléviseurs Samsung.
#[derive(Default)]
pub struct Controller {
    memories: BTreeMap<String, Memory>,
    televisions: BTreeMap<String, Television>,
    /// Ce qui a déjà été annoncé.
    told: Told,
}

/// Ce qui survit à un redémarrage. Le jeton ouvre le téléviseur : il ne s'écrit
/// jamais dans le journal.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    accepted: bool,
    token: Option<String>,
    hardware: Option<[u8; 6]>,
}

#[derive(Default)]
struct Told {
    memories: BTreeMap<String, Memory>,
    devices: Option<Vec<Device>>,
    nodes: Option<Vec<Node>>,
    cards: Vec<Card>,
}

#[derive(Default)]
struct Television {
    name: String,
    product: Option<String>,
    remote: Remote,
    reader: socket::Reader,
    refusals: u32,
    /// Une demande d'accord qui attend d'être à l'écran.
    ask: Option<u64>,
    /// La question sur l'état, en cours.
    status: Option<(Answer, u64)>,
    poll_ms: u64,
    /// Ce téléviseur a déjà dit son état.
    speaks: bool,
    misses: u32,
    /// La dernière réponse disait qu'il est en veille, et quand.
    standby_ms: Option<u64>,
    /// L'état annoncé à la maison. Vide s'il est injoignable, ou pas encore connu.
    on: Option<bool>,
    silent: bool,
    heard_ms: Option<u64>,
    want: Option<Want>,
    sound: Sound,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Remote {
    #[default]
    Closed,
    Opening {
        until_ms: u64,
    },
    /// Le téléviseur a répondu, et demande peut-être un accord à l'écran.
    Greeting {
        until_ms: u64,
    },
    Ready {
        since_ms: u64,
        heard_ms: u64,
    },
}

/// L'alimentation voulue.
struct Want {
    on: bool,
    /// La commande que l'hôte n'a pas encore vue partir.
    order: Option<u64>,
    since_ms: u64,
    /// Le moment à partir duquel appuyer sur la touche, une fois joignable.
    key_ms: Option<u64>,
    pressed_ms: Option<u64>,
}

#[derive(Default)]
struct Sound {
    place: Option<String>,
    queue: VecDeque<Ask>,
    asking: Option<(Ask, Answer, u64)>,
    level: Option<u8>,
    muted: bool,
    /// Le dernier volume annoncé.
    told: Option<Percent>,
    wanted: Option<(Percent, u64)>,
}

fn line(peer: &str, port: u16) -> Line {
    Line { peer: peer.to_owned(), port }
}

fn device(peer: &str) -> Option<DeviceId> {
    DeviceId::new(peer).ok()
}

impl Sound {
    /// Pose la prochaine question, une connexion à la fois.
    fn next(&mut self, peer: &str, now_ms: u64) -> Option<Output> {
        if self.asking.is_some() {
            return None;
        }
        let ask = self.queue.pop_front()?;
        self.asking = Some((ask, Answer::default(), now_ms + ANSWER_MS));
        Some(Output::Open(line(peer, SOUND_PORT)))
    }

    /// Demande le volume, sauf si une question attend déjà.
    fn listen(&mut self, peer: &str, now_ms: u64) -> Option<Output> {
        if self.asking.is_none() && self.queue.is_empty() {
            self.queue.extend(self.place.is_none().then_some(Ask::Where));
            self.queue.extend([Ask::Volume, Ask::Mute]);
        }
        self.next(peer, now_ms)
    }

    fn answered(&mut self, peer: &str, answer: Option<(u16, String)>, now_ms: u64) -> Vec<Output> {
        let Some((ask, ..)) = self.asking.take() else { return Vec::new() };
        let page = answer.filter(|(status, _)| *status == 200).map(|(_, page)| page);
        let mut out = vec![Output::Close(line(peer, SOUND_PORT))];
        let understood = match (ask, page) {
            (Ask::Where, page) => {
                self.place = Some(sound::place(&page.unwrap_or_default()));
                true
            }
            (Ask::Volume, Some(page)) => {
                self.level = sound::volume(&page);
                self.level.is_some()
            }
            (Ask::Mute, page) => {
                // Certains modèles ne connaissent pas le silence.
                self.muted = page.and_then(|page| sound::muted(&page)).unwrap_or(false);
                out.extend(self.tell(peer));
                true
            }
            (Ask::SetVolume(_) | Ask::SetMute(_), Some(_)) => true,
            (_, None) => false,
        };
        if !understood {
            self.queue.clear();
            self.level = None;
            self.place = None;
        }
        out.extend(self.next(peer, now_ms));
        out
    }

    fn tell(&mut self, peer: &str) -> Option<Output> {
        let level = Percent::new(if self.muted { 0 } else { self.level? }).ok()?;
        let reached = self.wanted.is_some_and(|(wanted, _)| wanted == level);
        if reached {
            self.wanted = None;
        }
        // Une valeur déjà connue confirme parfois une commande.
        if !reached && self.told == Some(level) {
            return None;
        }
        self.told = Some(level);
        device(peer).map(|device| Output::State(device, State::Volume(level)))
    }
}

impl Television {
    fn progress(&self, accepted: bool) -> Progress {
        match self.remote {
            _ if accepted => Progress::Ready,
            Remote::Opening { .. } => Progress::Joining,
            _ => Progress::NeedsCode,
        }
    }

    fn ready(&self) -> bool {
        matches!(self.remote, Remote::Ready { .. })
    }

    /// Ouvre la télécommande.
    fn call(&mut self, peer: &str, now_ms: u64) -> Output {
        self.remote = Remote::Opening { until_ms: now_ms + ANSWER_MS };
        self.reader = socket::Reader::default();
        Output::Open(line(peer, REMOTE_PORT))
    }

    fn hang_up(&mut self, peer: &str) -> Option<Output> {
        let open = std::mem::take(&mut self.remote) != Remote::Closed;
        open.then(|| Output::Close(line(peer, REMOTE_PORT)))
    }

    fn poll(&mut self, peer: &str, now_ms: u64) -> Output {
        self.status = Some((Answer::default(), now_ms + ANSWER_MS));
        Output::Open(line(peer, STATUS_PORT))
    }

    fn answer(&mut self, result: Result<(), RequestError>) -> Option<Output> {
        self.ask.take().map(|ask| Output::Answer(ask, result))
    }

    /// Ce que le téléviseur dit de son état, ou rien s'il ne répond pas.
    fn learned(&mut self, peer: &str, memory: &mut Memory, status: Option<Status>, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.status = None;
        self.standby_ms = None;
        let on = if let Some(Status { on, model, hardware }) = status {
            self.speaks |= on.is_some();
            self.misses = 0;
            self.heard_ms = Some(now_ms);
            self.product = model.map(|model| format!("Samsung {model}")).or(self.product.take());
            memory.hardware = hardware.or(memory.hardware);
            if on == Some(false) {
                self.standby_ms = Some(now_ms);
            }
            Some(on.unwrap_or_else(|| self.ready()))
        } else {
            self.misses += 1;
            // Une seule réponse perdue ne veut pas dire qu'il s'éteint.
            if self.ready() && !(self.speaks && self.misses > 1) {
                Some(self.on != Some(false))
            } else {
                out.extend(self.hang_up(peer));
                None
            }
        };
        // Sans autre moyen de savoir, une télécommande qui s'ouvre dit qu'il est allumé.
        let call = on == Some(true) || (self.standby_ms.is_none() && !self.speaks);
        if call && self.remote == Remote::Closed {
            out.push(self.call(peer, now_ms));
        }
        out.extend(self.settle(peer, on, memory.hardware.is_some()));
        if self.standby_ms.is_some() && self.want.is_none() {
            out.extend(self.hang_up(peer));
        }
        if on == Some(true) {
            out.extend(self.sound.listen(peer, now_ms));
        }
        if let Remote::Ready { heard_ms, .. } = self.remote {
            if heard_ms + SILENCE_MS <= now_ms {
                out.extend(self.hang_up(peer));
            } else {
                out.push(Output::Send(line(peer, REMOTE_PORT), socket::ping()));
            }
        }
        out.extend(self.pursue(peer, memory.hardware, now_ms));
        self.poll_ms = now_ms + if self.want.is_some() || self.sound.wanted.is_some() { SOON_MS } else { POLL_MS };
        out
    }

    /// Annonce l'alimentation. Un téléviseur que Genkano sait réveiller est éteint
    /// quand il se tait, et non perdu : il peut être allumé.
    fn settle(&mut self, peer: &str, on: Option<bool>, wakes: bool) -> Vec<Output> {
        let Some(device) = device(peer) else { return Vec::new() };
        let on = on.or(wakes.then_some(false));
        let mut out = Vec::new();
        let reached = self.want.take_if(|want| Some(want.on) == on);
        if let Some(order) = reached.as_ref().and_then(|want| want.order) {
            out.push(Output::Sent(order, State::Power(on == Some(true))));
        }
        let first = self.on.is_none() && !self.silent;
        if on.is_some() != self.on.is_some() || first {
            out.push(Output::Available(device.clone(), on.is_some()));
        }
        if let Some(on) = on.filter(|on| self.on != Some(*on) || reached.is_some()) {
            out.push(Output::State(device, State::Power(on)));
        }
        self.on = on;
        self.silent = on.is_none();
        if on != Some(true) {
            self.sound = Sound { place: self.sound.place.take(), ..Sound::default() };
            out.push(Output::Close(line(peer, SOUND_PORT)));
        }
        out
    }

    /// Fait ce qu'il faut pour allumer le téléviseur.
    fn pursue(&mut self, peer: &str, hardware: Option<[u8; 6]>, now_ms: u64) -> Vec<Output> {
        let Some(want) = &mut self.want else { return Vec::new() };
        let mut out = Vec::new();
        if want.since_ms + WAKING_MS <= now_ms {
            self.want = None;
            return out;
        }
        if !want.on {
            return out;
        }
        let late = |since_ms: u64| since_ms + ALONE_MS <= now_ms;
        let stuck = want.pressed_ms.map_or_else(|| late(want.since_ms + ALONE_MS), late);
        if (self.standby_ms.is_none() || stuck)
            && let Some(hardware) = hardware
        {
            out.push(Output::Wake(peer.to_owned(), hardware));
        }
        let Some(standby_ms) = self.standby_ms else { return out };
        let key_ms = *want.key_ms.get_or_insert(now_ms + ALONE_MS);
        match self.remote {
            Remote::Ready { since_ms, .. } => {
                if want.pressed_ms.is_none() && key_ms <= now_ms && since_ms + SETTLE_MS <= standby_ms {
                    want.pressed_ms = Some(now_ms);
                    out.push(Output::Send(line(peer, REMOTE_PORT), socket::text(&remote::press(Key::Power))));
                }
            }
            Remote::Closed => out.push(self.call(peer, now_ms)),
            Remote::Opening { .. } | Remote::Greeting { .. } => {}
        }
        out
    }
}

impl Want {
    /// Le téléviseur tarde : l'hôte ne peut pas attendre plus.
    fn release(&mut self, now_ms: u64) -> Option<Output> {
        let order = self.order.take_if(|_| self.since_ms + HOLD_MS <= now_ms)?;
        Some(Output::Sent(order, State::Power(self.on)))
    }
}

impl Controller {
    /// Reprend avec ce que rend [`saved`](local::Controller::saved).
    pub fn new(saved: &[u8]) -> Self {
        let memories: BTreeMap<String, Memory> = serde_json::from_slice(saved).unwrap_or_default();
        Self { told: Told { memories: memories.clone(), ..Told::default() }, memories, ..Self::default() }
    }

    fn accepted(&self, peer: &str) -> bool {
        self.memories.get(peer).is_some_and(|memory| memory.accepted)
    }

    /// Annonce d'abord ce qui a changé dans la liste, puis le reste.
    fn finish(&mut self, rest: Vec<Output>) -> Vec<Output> {
        let mut out = Vec::new();
        if self.told.memories != self.memories {
            self.told.memories.clone_from(&self.memories);
            out.push(Output::Save);
        }
        let ready = self.televisions.iter().filter(|(peer, _)| self.accepted(peer));
        let devices = ready.filter_map(|(peer, tv)| {
            Some(Device {
                id: device(peer)?,
                name: tv.name.clone(),
                placement: None,
                capabilities: [Capability::Power, Capability::Volume].into(),
                thermostat: None,
                actions: Default::default(),
            })
        });
        let devices = Some(devices.collect());
        if self.told.devices != devices {
            self.told.devices.clone_from(&devices);
            out.extend(devices.map(Output::Devices));
        }
        let node = |(peer, tv): (&String, &Television)| {
            let accepted = self.accepted(peer);
            Node {
                address: peer.clone(),
                name: tv.name.clone(),
                product: tv.product.clone(),
                progress: tv.progress(accepted),
                devices: device(peer).into_iter().filter(|_| accepted).collect(),
                health: Health {
                    silent: tv.silent,
                    last_heard_ms: tv.heard_ms.filter(|_| tv.silent),
                    ..Health::default()
                },
                calls: Vec::new(),
            }
        };
        let nodes = Some(self.televisions.iter().map(node).collect());
        if self.told.nodes != nodes {
            self.told.nodes.clone_from(&nodes);
            out.extend(nodes.map(|nodes| {
                Output::Network(Network { open_until_ms: None, availability: true, bluetooth: false, nodes })
            }));
        }
        out.extend(rest);
        let card = |(peer, tv): (&String, &Television)| Card {
            id: peer.clone(),
            title: tv.name.clone(),
            lines: vec![("Téléviseur".into(), "Allumé".into())],
            buttons: vec![("home", "Accueil"), ("back", "Retour"), ("source", "Source")],
        };
        let shown = self.televisions.iter().filter(|(_, tv)| tv.on == Some(true) && tv.ready());
        let cards: Vec<_> = shown.map(card).take(MAX_CARDS).collect();
        if self.told.cards != cards {
            self.told.cards.clone_from(&cards);
            out.push(Output::Cards(cards));
        }
        out
    }

    /// Le téléviseur ne connaît pas, ou plus, Genkano. Il faudra un accord.
    fn unpair(&mut self, peer: &str, error: RequestError) -> Vec<Output> {
        let (Some(tv), Some(memory)) = (self.televisions.get_mut(peer), self.memories.get_mut(peer)) else {
            return Vec::new();
        };
        let mut out: Vec<_> = tv.hang_up(peer).into_iter().chain(tv.answer(Err(error))).collect();
        if memory.accepted {
            let warning = format!("{} : le téléviseur ne reconnaît plus Genkano, un accord est nécessaire", tv.name);
            out.extend([Output::Close(line(peer, STATUS_PORT)), Output::Close(line(peer, SOUND_PORT))]);
            out.push(Output::Warning(warning));
        }
        *memory = Memory { hardware: memory.hardware, ..Memory::default() };
        *tv = Television {
            name: std::mem::take(&mut tv.name),
            product: tv.product.take(),
            silent: error == RequestError::Offline,
            ..Television::default()
        };
        out
    }

    /// La télécommande s'est fermée avant, ou sans, un accord.
    fn dropped(&mut self, peer: &str, weight: u32, error: RequestError) -> Vec<Output> {
        let accepted = self.accepted(peer);
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        // Un téléviseur endormi ne demande rien à personne.
        tv.refusals += if tv.on == Some(true) { weight } else { 0 };
        if !accepted || tv.refusals >= FORGOTTEN {
            return self.unpair(peer, error);
        }
        tv.hang_up(peer).into_iter().collect()
    }

    fn remote(&mut self, peer: &str, heard: socket::Heard, now_ms: u64) -> Vec<Output> {
        let (Some(tv), Some(memory)) = (self.televisions.get_mut(peer), self.memories.get_mut(peer)) else {
            return Vec::new();
        };
        match heard {
            socket::Heard::Accepted => {
                tv.remote = Remote::Greeting { until_ms: now_ms + CONSENT_MS };
                tv.silent = false;
                tv.answer(Ok(())).into_iter().collect()
            }
            socket::Heard::Reply(reply) => vec![Output::Send(line(peer, REMOTE_PORT), reply)],
            socket::Heard::Closed => self.hung_up(peer),
            socket::Heard::Text(text) => match remote::heard(&text) {
                remote::Heard::Welcome(token) => {
                    if !tv.ready() {
                        tv.remote = Remote::Ready { since_ms: now_ms, heard_ms: now_ms };
                    }
                    tv.refusals = 0;
                    memory.token = token.or(memory.token.take());
                    let fresh = !std::mem::replace(&mut memory.accepted, true);
                    // L'état est demandé sans attendre : ce modèle ne le dit peut-être qu'ainsi.
                    if fresh || !tv.speaks {
                        tv.poll_ms = now_ms;
                    }
                    Vec::new()
                }
                remote::Heard::Refused => self.unpair(peer, RequestError::Refused),
                remote::Heard::Unanswered => self.dropped(peer, UNANSWERED, RequestError::NoAnswer),
                remote::Heard::Nothing => Vec::new(),
            },
        }
    }

    fn hung_up(&mut self, peer: &str) -> Vec<Output> {
        match self.televisions.get(peer).map(|tv| tv.remote) {
            Some(Remote::Opening { .. }) => self.dropped(peer, 0, RequestError::Offline),
            Some(Remote::Greeting { .. }) => self.dropped(peer, HUNG_UP, RequestError::Refused),
            Some(Remote::Ready { .. }) => {
                let tv = self.televisions.get_mut(peer);
                tv.and_then(|tv| tv.hang_up(peer)).into_iter().collect()
            }
            Some(Remote::Closed) | None => Vec::new(),
        }
    }

    fn learned(&mut self, peer: &str, status: Option<Status>, now_ms: u64) -> Vec<Output> {
        let (Some(tv), Some(memory)) = (self.televisions.get_mut(peer), self.memories.get_mut(peer)) else {
            return Vec::new();
        };
        let mut out = vec![Output::Close(line(peer, STATUS_PORT))];
        out.extend(tv.learned(peer, memory, status, now_ms));
        out
    }

    /// De nouveaux octets, ou la fin, pour une question en HTTP.
    fn answered(&mut self, at: &Line, data: &[u8], ended: bool, now_ms: u64) -> Vec<Output> {
        let Some(tv) = self.televisions.get_mut(&at.peer) else { return Vec::new() };
        let answer = match at.port {
            STATUS_PORT => tv.status.as_mut().map(|(answer, _)| answer),
            _ => tv.sound.asking.as_mut().map(|(_, answer, _)| answer),
        };
        let Some(answer) = answer else { return Vec::new() };
        answer.add(data);
        let read = match answer.read(ended) {
            Ok(None) => return Vec::new(),
            Ok(read) => read,
            Err(http::NotHttp) => None,
        };
        if at.port == STATUS_PORT {
            let status = read.filter(|(status, _)| *status == 200).and_then(|(_, page)| status::read(&page));
            self.learned(&at.peer, status, now_ms)
        } else {
            tv.sound.answered(&at.peer, read, now_ms)
        }
    }

    fn order(&mut self, order: u64, id: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Failed(order, reason.into())];
        let peer = id.as_str();
        let Some(tv) = self.televisions.get_mut(peer) else { return failed("le téléviseur est inconnu") };
        let hardware = self.memories.get(peer).and_then(|memory| memory.hardware);
        // Une nouvelle commande remplace l'ancienne.
        match command {
            Command::SetPower(on) => {
                let mut out = Vec::new();
                if let Some(old) = tv.want.take().and_then(|want| want.order) {
                    out.push(Output::Failed(old, "une commande plus récente l'a remplacée".into()));
                }
                if tv.on == Some(on) {
                    out.extend([Output::Sent(order, State::Power(on)), Output::State(id.clone(), State::Power(on))]);
                    return out;
                }
                let possible = if on { tv.on == Some(false) } else { tv.on == Some(true) && tv.ready() };
                if !possible {
                    out.extend(failed(UNREACHABLE));
                    return out;
                }
                tv.want = Some(Want {
                    on,
                    order: Some(order),
                    since_ms: now_ms,
                    key_ms: tv.standby_ms.map(|_| now_ms),
                    pressed_ms: None,
                });
                if on {
                    out.extend(tv.pursue(peer, hardware, now_ms));
                } else {
                    out.push(Output::Send(line(peer, REMOTE_PORT), socket::text(&remote::press(Key::Power))));
                }
                tv.poll_ms = tv.poll_ms.min(now_ms + SOON_MS);
                out
            }
            Command::SetVolume(wanted) => {
                if tv.on != Some(true) {
                    return failed(UNREACHABLE);
                }
                if tv.sound.level.is_none() {
                    return failed("ce téléviseur ne dit pas son volume");
                }
                let speak = tv.sound.muted && wanted.get() > 0;
                let asks = [Ask::SetVolume(wanted.get()), Ask::Volume, Ask::Mute];
                tv.sound.queue = speak.then_some(Ask::SetMute(false)).into_iter().chain(asks).collect();
                tv.sound.wanted = Some((wanted, now_ms + VOLUME_MS));
                tv.poll_ms = tv.poll_ms.min(now_ms + SOON_MS);
                let sent = Output::Sent(order, State::Volume(wanted));
                [sent].into_iter().chain(tv.sound.next(peer, now_ms)).collect()
            }
            _ => failed("le téléviseur ne sait pas exécuter la commande"),
        }
    }
}

impl local::Controller for Controller {
    fn peers(&mut self, peers: Vec<Peer>, now_ms: u64) -> Vec<Output> {
        let kept = |id: &String| peers.iter().any(|peer| peer.id == *id);
        self.televisions.retain(|id, _| kept(id));
        self.memories.retain(|id, _| kept(id));
        let mut out = vec![Output::Online(true)];
        for Peer { id, name } in peers {
            let tv = self.televisions.entry(id.clone()).or_insert_with(|| {
                let mut tv = Television::default();
                match self.memories.get(&id) {
                    Some(memory) if memory.accepted => out.push(tv.poll(&id, now_ms)),
                    // Une demande ne s'affiche pas à chaque redémarrage de la maison.
                    Some(_) => {}
                    None => {
                        self.memories.insert(id.clone(), Memory::default());
                        out.push(tv.call(&id, now_ms));
                    }
                }
                tv
            });
            tv.name = name;
        }
        self.finish(out)
    }

    fn opened(&mut self, at: &Line, _certificate: &[u8], _now_ms: u64) -> Vec<Output> {
        // Le certificat change avec les mises à jour du téléviseur : il ne prouve rien.
        let peer = at.peer.as_str();
        let Some(tv) = self.televisions.get(peer) else { return Vec::new() };
        let first = match at.port {
            REMOTE_PORT if matches!(tv.remote, Remote::Opening { .. }) => {
                let token = self.memories.get(peer).and_then(|memory| memory.token.as_deref());
                Some(socket::hello(&remote::path(token)))
            }
            STATUS_PORT => tv.status.as_ref().map(|_| http::get(status::PATH)),
            SOUND_PORT => tv.sound.asking.as_ref().map(|(ask, ..)| ask.written(tv.sound.place.as_deref())),
            _ => None,
        };
        vec![first.map_or_else(|| Output::Close(at.clone()), |first| Output::Send(at.clone(), first))]
    }

    fn closed(&mut self, at: &Line, now_ms: u64) -> Vec<Output> {
        let out = if at.port == REMOTE_PORT { self.hung_up(&at.peer) } else { self.answered(at, &[], true, now_ms) };
        self.finish(out)
    }

    fn received(&mut self, at: &Line, data: &[u8], now_ms: u64) -> Vec<Output> {
        if at.port != REMOTE_PORT {
            let out = self.answered(at, data, false, now_ms);
            return self.finish(out);
        }
        let Some(tv) = self.televisions.get_mut(&at.peer) else { return Vec::new() };
        if tv.remote == Remote::Closed {
            return Vec::new();
        }
        tv.heard_ms = Some(now_ms);
        if let Remote::Ready { heard_ms, .. } = &mut tv.remote {
            *heard_ms = now_ms;
        }
        let mut out = Vec::new();
        if let Ok(messages) = tv.reader.read(data) {
            for message in messages {
                out.extend(self.remote(&at.peer, message, now_ms));
            }
        } else {
            let warning = format!("{} : ce qui répond n'est pas la télécommande d'un téléviseur Samsung", tv.name);
            out.push(Output::Warning(warning));
            out.extend(self.dropped(&at.peer, HUNG_UP, RequestError::Refused));
        }
        self.finish(out)
    }

    fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let out = self.order(order, device, command, now_ms);
        self.finish(out)
    }

    fn request(&mut self, ask: u64, request: Request, now_ms: u64) -> Vec<Output> {
        let refused = |error| vec![Output::Answer(ask, Err(error))];
        // Un accord se donne à l'écran : il n'y a pas de code.
        let Request::Pair { address, code: None } = request else { return refused(RequestError::Refused) };
        let accepted = self.accepted(&address);
        let Some(tv) = self.televisions.get_mut(&address) else { return refused(RequestError::UnknownNode) };
        if accepted {
            return refused(RequestError::Refused);
        }
        let mut out: Vec<_> = tv.answer(Err(RequestError::Refused)).into_iter().collect();
        tv.ask = Some(ask);
        out.push(tv.call(&address, now_ms));
        self.finish(out)
    }

    fn tapped(&mut self, card: &str, button: &str) -> Vec<Output> {
        let key = match button {
            "home" => Key::Home,
            "back" => Key::Back,
            "source" => Key::Source,
            _ => return Vec::new(),
        };
        let ready = self.accepted(card) && self.televisions.get(card).is_some_and(Television::ready);
        if ready { vec![Output::Send(line(card, REMOTE_PORT), socket::text(&remote::press(key)))] } else { Vec::new() }
    }

    fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let peers: Vec<_> = self.televisions.keys().cloned().collect();
        for peer in peers {
            match self.televisions.get(&peer).map(|tv| tv.remote) {
                Some(Remote::Opening { until_ms }) if until_ms <= now_ms => {
                    out.extend(self.dropped(&peer, 0, RequestError::Offline));
                }
                Some(Remote::Greeting { until_ms }) if until_ms <= now_ms => {
                    out.extend(self.dropped(&peer, UNANSWERED, RequestError::NoAnswer));
                }
                _ => {}
            }
            if !self.accepted(&peer) {
                continue;
            }
            let Some(tv) = self.televisions.get_mut(&peer) else { continue };
            out.extend(tv.want.as_mut().and_then(|want| want.release(now_ms)));
            tv.sound.wanted.take_if(|(_, until_ms)| *until_ms <= now_ms);
            if tv.sound.asking.as_ref().is_some_and(|(.., until_ms)| *until_ms <= now_ms) {
                out.extend(tv.sound.answered(&peer, None, now_ms));
            }
            match &tv.status {
                Some((_, until_ms)) if *until_ms <= now_ms => out.extend(self.learned(&peer, None, now_ms)),
                None if tv.poll_ms <= now_ms => out.push(tv.poll(&peer, now_ms)),
                _ => {}
            }
        }
        self.finish(out)
    }

    fn wake_ms(&self) -> Option<u64> {
        let at = |(peer, tv): (&String, &Television)| {
            let remote = match tv.remote {
                Remote::Opening { until_ms } | Remote::Greeting { until_ms } => Some(until_ms),
                Remote::Closed | Remote::Ready { .. } => None,
            };
            let status = tv.status.as_ref().map_or(tv.poll_ms, |(_, until_ms)| *until_ms);
            let sound = tv.sound.asking.as_ref().map(|(.., until_ms)| *until_ms);
            let status = self.accepted(peer).then_some(status);
            let held = tv.want.as_ref().filter(|want| want.order.is_some()).map(|want| want.since_ms + HOLD_MS);
            [remote, status, sound, held].into_iter().flatten().min()
        };
        self.televisions.iter().filter_map(at).min()
    }

    fn saved(&self) -> Vec<u8> {
        serde_json::to_vec(&self.memories).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use genkano_link::local::Controller as _;

    use super::*;
    use crate::socket::tests::{ACCEPTED, plain, said};

    const ID: &str = "3";
    const TOKEN: &str = "12345678";

    /// Ce que fait le téléviseur quand on lui demande un accord.
    #[derive(Clone, Copy, PartialEq)]
    enum Person {
        Accepts,
        Refuses,
        Sleeps,
    }

    /// Un téléviseur, sa maison et une horloge.
    struct Scene {
        house: Controller,
        now_ms: u64,
        /// Il répond sur le réseau.
        reachable: bool,
        /// Il dit son état sur ce port.
        speaks: bool,
        on: bool,
        person: Person,
        token: Option<&'static str>,
        level: u8,
        muted: bool,
        /// Le son ne répond pas.
        deaf: bool,
        /// Allumé par le réseau, il répond d'abord en veille.
        drowsy: bool,
        open: Vec<u16>,
        keys: Vec<String>,
        wakes: usize,
        /// Tout ce que la maison a appris.
        told: Vec<Output>,
    }

    impl Scene {
        fn new(saved: &[u8]) -> Self {
            let mut scene = Self {
                house: Controller::new(saved),
                now_ms: 0,
                reachable: true,
                speaks: true,
                on: true,
                person: Person::Accepts,
                token: None,
                level: 12,
                muted: false,
                deaf: false,
                drowsy: false,
                open: Vec::new(),
                keys: Vec::new(),
                wakes: 0,
                told: Vec::new(),
            };
            if saved != b"" {
                scene.token = Some(TOKEN);
            }
            scene
        }

        fn begin(&mut self) {
            let out = self.house.peers(vec![Peer { id: ID.into(), name: "Salon".into() }], self.now_ms);
            self.play(out);
        }

        fn joined() -> Self {
            let mut scene = Self::new(b"");
            scene.begin();
            scene.run(1_000);
            scene.told.clear();
            scene
        }

        fn play(&mut self, first: Vec<Output>) {
            let mut due = VecDeque::from(first);
            while let Some(output) = due.pop_front() {
                let more = match &output {
                    Output::Open(at) => {
                        let served = self.reachable
                            && (at.port != STATUS_PORT || self.speaks)
                            && (at.port != SOUND_PORT || !self.deaf);
                        self.open.retain(|port| *port != at.port);
                        if served {
                            self.open.push(at.port);
                            self.house.opened(at, &[], self.now_ms)
                        } else {
                            self.house.closed(at, self.now_ms)
                        }
                    }
                    Output::Close(at) => {
                        self.open.retain(|port| *port != at.port);
                        Vec::new()
                    }
                    Output::Send(at, bytes) => {
                        assert!(self.open.contains(&at.port), "{at:?}");
                        let answer = self.answer(at.port, bytes);
                        if answer.is_empty() { Vec::new() } else { self.house.received(at, &answer, self.now_ms) }
                    }
                    Output::Wake(_, hardware) => {
                        assert_eq!(hardware, &[0x64, 0x1c, 0xb0, 1, 2, 3]);
                        self.wakes += 1;
                        if !self.reachable {
                            (self.reachable, self.on) = (true, !self.drowsy);
                        }
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
                due.extend(more);
                self.told.push(output);
            }
        }

        fn answer(&mut self, port: u16, bytes: &[u8]) -> Vec<u8> {
            let page = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            let event = |text: String| said(0x81, text.as_bytes());
            let text = String::from_utf8_lossy(bytes).into_owned();
            if port == STATUS_PORT {
                let power = if self.on { "on" } else { "standby" };
                return page(&format!(
                    r#"{{"device":{{"PowerState":"{power}","modelName":"QN65Q60","wifiMac":"64:1c:b0:01:02:03"}}}}"#
                ))
                .into_bytes();
            }
            if port == SOUND_PORT {
                let value =
                    |name: &str| text.split_once(&format!("<{name}>")).and_then(|(_, rest)| rest.split('<').next());
                if let Some(level) = value("DesiredVolume") {
                    self.level = level.parse().unwrap();
                }
                if let Some(muted) = value("DesiredMute") {
                    self.muted = muted == "1";
                }
                let (level, muted) = (self.level, u8::from(self.muted));
                let body = format!("<CurrentVolume>{level}</CurrentVolume><CurrentMute>{muted}</CurrentMute>");
                return page(&body).into_bytes();
            }
            if text.starts_with("GET ") {
                let known = self.token.is_some_and(|token| text.contains(&format!("&token={token} ")));
                let token = || event(format!(r#"{{"event":"ms.channel.connect","data":{{"token":"{TOKEN}"}}}}"#));
                let then = match self.person {
                    _ if known => event(r#"{"event":"ms.channel.connect","data":{}}"#.into()),
                    Person::Accepts => {
                        self.token = Some(TOKEN);
                        token()
                    }
                    Person::Refuses => event(r#"{"event":"ms.channel.unauthorized"}"#.into()),
                    Person::Sleeps => Vec::new(),
                };
                return [ACCEPTED, &then].concat();
            }
            match plain(bytes) {
                (9, _) => said(0x8a, b""),
                (_, sent) => {
                    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
                    let key = sent["params"]["DataOfCmd"].as_str().unwrap();
                    self.on ^= key == "KEY_POWER";
                    self.keys.push(key.into());
                    Vec::new()
                }
            }
        }

        fn run(&mut self, for_ms: u64) {
            let end_ms = self.now_ms + for_ms;
            while let Some(at_ms) = self.house.wake_ms().filter(|at_ms| *at_ms <= end_ms) {
                self.now_ms = self.now_ms.max(at_ms);
                let out = self.house.timer(self.now_ms);
                self.play(out);
            }
            self.now_ms = end_ms;
        }

        fn command(&mut self, order: u64, command: Command) {
            let out = self.house.command(order, &device(ID).unwrap(), command, self.now_ms);
            self.play(out);
        }

        fn progress(&self) -> Progress {
            self.house.told.nodes.as_ref().unwrap()[0].progress
        }

        fn states(&self) -> Vec<State> {
            let state = |output: &Output| if let Output::State(_, state) = output { Some(*state) } else { None };
            self.told.iter().filter_map(state).collect()
        }

        fn has(&self, output: &Output) -> bool {
            self.told.contains(output)
        }
    }

    fn volume(level: u8) -> Percent {
        Percent::new(level).unwrap()
    }

    #[test]
    fn an_accord_joins_a_television_for_good() {
        let mut scene = Scene::new(b"");
        scene.begin();
        scene.run(1_000);
        assert_eq!(scene.progress(), Progress::Ready);
        assert!(scene.has(&Output::Available(device(ID).unwrap(), true)) && scene.has(&Output::Save));
        assert_eq!(scene.states(), [State::Power(true), State::Volume(volume(12))]);
        assert_eq!(scene.house.told.nodes.as_ref().unwrap()[0].product.as_deref(), Some("Samsung QN65Q60"));
        assert_eq!(scene.house.told.cards.len(), 1);
        // Rien n'est annoncé deux fois.
        scene.told.clear();
        scene.run(60_000);
        assert_eq!(scene.states(), []);
        assert!(
            !scene.told.iter().any(|output| matches!(output, Output::Network(_) | Output::Save | Output::Cards(_)))
        );

        // La même maison, redémarrée, montre son jeton : personne n'a rien à accepter.
        let mut again = Scene::new(&scene.house.saved());
        again.person = Person::Refuses;
        again.begin();
        again.run(20_000);
        assert_eq!((again.progress(), again.states().len()), (Progress::Ready, 2));
        assert!(!again.has(&Output::Save));
        // Retiré, il est oublié.
        let out = again.house.peers(Vec::new(), 0);
        assert!(out.contains(&Output::Save) && again.house.saved() == b"{}");
    }

    #[test]
    fn a_missed_accord_can_be_asked_again() {
        for person in [Person::Refuses, Person::Sleeps] {
            let mut scene = Scene::new(b"");
            scene.person = person;
            scene.begin();
            assert_eq!(scene.progress(), Progress::NeedsCode);
            scene.run(CONSENT_MS + 1_000);
            assert_eq!((scene.progress(), scene.open.len()), (Progress::NeedsCode, 0));
            assert_eq!(scene.house.wake_ms(), None);
            // Un redémarrage ne demande rien de plus.
            let mut again = Scene::new(&scene.house.saved());
            again.begin();
            assert!(again.open.is_empty());

            let ask = |address: &str, code| Request::Pair { address: address.into(), code };
            scene.person = Person::Accepts;
            let out = scene.house.request(7, ask(ID, None), scene.now_ms);
            scene.play(out);
            assert!(scene.has(&Output::Answer(7, Ok(()))));
            assert_eq!(scene.progress(), Progress::Ready);
            let code = genkano_link::ShownCode::new("4AB3F1").ok();
            for (wrong, error) in [
                (ask(ID, None), RequestError::Refused),
                (ask(ID, code), RequestError::Refused),
                (ask("9", None), RequestError::UnknownNode),
            ] {
                assert_eq!(scene.house.request(8, wrong, 0), [Output::Answer(8, Err(error))]);
            }
        }
        // Personne à cette adresse.
        let mut scene = Scene::new(b"");
        scene.reachable = false;
        scene.begin();
        let out = scene.house.request(1, Request::Pair { address: ID.into(), code: None }, 0);
        scene.play(out);
        assert!(scene.has(&Output::Answer(1, Err(RequestError::Offline))));
        assert!(scene.house.told.nodes.as_ref().unwrap()[0].health.silent);
    }

    #[test]
    fn power_goes_down_and_up() {
        let mut scene = Scene::joined();
        scene.command(1, Command::SetPower(true));
        assert_eq!((scene.states(), scene.keys.len()), (vec![State::Power(true)], 0));
        scene.told.clear();
        scene.command(2, Command::SetPower(false));
        scene.run(2_000);
        assert!(scene.has(&Output::Sent(2, State::Power(false))));
        assert_eq!(scene.states(), [State::Power(false)]);
        assert!(scene.house.told.cards.is_empty());
        scene.run(30_000);
        assert!(scene.open.is_empty());

        // Il s'endort pour de bon : une réponse perdue ne veut pas dire allumé.
        let mut deep = Scene::joined();
        deep.command(2, Command::SetPower(false));
        deep.run(1_500);
        deep.reachable = false;
        deep.run(40_000);
        assert_eq!(deep.states(), [State::Power(false)]);

        // En veille légère, une touche suffit.
        scene.told.clear();
        scene.command(3, Command::SetPower(true));
        scene.run(7_000);
        assert!(scene.on && scene.has(&Output::Sent(3, State::Power(true))));
        assert_eq!((scene.keys.len(), scene.wakes), (2, 0));
        assert_eq!(scene.states(), [State::Power(true), State::Volume(volume(12))]);
    }

    #[test]
    fn a_sleeping_television_is_woken() {
        for drowsy in [false, true] {
            let mut scene = Scene::joined();
            (scene.on, scene.reachable, scene.drowsy) = (false, false, drowsy);
            scene.run(40_000);
            // Il est éteint, pas perdu.
            assert_eq!(scene.states(), [State::Power(false)]);
            assert!(!scene.has(&Output::Available(device(ID).unwrap(), false)));
            scene.told.clear();
            scene.command(1, Command::SetPower(true));
            scene.run(20_000);
            assert!(scene.on && scene.wakes > 0);
            assert_eq!(scene.keys.len(), usize::from(drowsy));
            assert_eq!(scene.states()[0], State::Power(true));
        }
        // Débranché, il ne se réveille pas : la commande part, sans confirmation.
        let mut scene = Scene::joined();
        (scene.on, scene.reachable) = (false, false);
        scene.run(40_000);
        scene.command(1, Command::SetPower(true));
        scene.reachable = false;
        scene.told.clear();
        for _ in 0..100 {
            scene.run(1_000);
            scene.reachable = false;
        }
        assert!(scene.has(&Output::Sent(1, State::Power(true))));
        assert_eq!(scene.states(), []);
        assert!(scene.house.televisions[ID].want.is_none());
    }

    #[test]
    fn the_volume_is_set_and_followed() {
        let mut scene = Scene::joined();
        scene.command(1, Command::SetVolume(volume(30)));
        assert_eq!((scene.level, scene.states()), (30, vec![State::Volume(volume(30))]));
        assert!(scene.has(&Output::Sent(1, State::Volume(volume(30)))));
        // Le même volume est confirmé aussi.
        scene.told.clear();
        scene.command(2, Command::SetVolume(volume(30)));
        assert_eq!(scene.states(), [State::Volume(volume(30))]);
        // Quelqu'un prend la télécommande.
        scene.told.clear();
        scene.muted = true;
        scene.run(POLL_MS);
        assert_eq!(scene.states(), [State::Volume(volume(0))]);
        scene.command(3, Command::SetVolume(volume(20)));
        assert_eq!((scene.level, scene.muted), (20, false));
        // Sans réponse du son, la maison le dit au lieu d'attendre.
        scene.deaf = true;
        scene.run(POLL_MS);
        scene.command(4, Command::SetVolume(volume(10)));
        assert!(scene.told.iter().any(|output| matches!(output, Output::Failed(4, _))));
        scene.deaf = false;
        scene.run(POLL_MS);
        scene.command(5, Command::SetVolume(volume(10)));
        assert_eq!(scene.level, 10);
        assert!(matches!(
            scene.house.command(6, &device(ID).unwrap(), Command::SetLock(true), 0)[..],
            [Output::Failed(6, _)]
        ));
    }

    #[test]
    fn a_model_without_a_status_still_works() {
        let mut scene = Scene::new(b"");
        scene.speaks = false;
        scene.begin();
        scene.run(60_000);
        assert_eq!(scene.states(), [State::Power(true), State::Volume(volume(12))]);
        scene.reachable = false;
        let out = scene.house.closed(&line(ID, REMOTE_PORT), scene.now_ms);
        scene.play(out);
        scene.run(20_000);
        // Genkano ne sait pas le réveiller : il est perdu de vue.
        assert!(scene.has(&Output::Available(device(ID).unwrap(), false)));
        scene.command(1, Command::SetPower(true));
        assert!(matches!(scene.told.last(), Some(Output::Failed(1, reason)) if reason == UNREACHABLE));
        scene.reachable = true;
        scene.told.clear();
        scene.run(20_000);
        assert_eq!(scene.states(), [State::Power(true), State::Volume(volume(12))]);
    }

    #[test]
    fn a_television_that_forgot_asks_again() {
        let mut scene = Scene::joined();
        (scene.token, scene.person) = (None, Person::Refuses);
        let out = scene.house.closed(&line(ID, REMOTE_PORT), scene.now_ms);
        scene.play(out);
        assert_eq!(scene.progress(), Progress::Ready);
        scene.run(POLL_MS);
        assert_eq!(scene.progress(), Progress::NeedsCode);
        assert_eq!(scene.house.told.devices, Some(Vec::new()));
        assert!(!String::from_utf8(scene.house.saved()).unwrap().contains(TOKEN));

        // Sans réponse à l'écran, il faut plusieurs essais pour le croire.
        let mut scene = Scene::joined();
        (scene.token, scene.person) = (None, Person::Sleeps);
        let out = scene.house.closed(&line(ID, REMOTE_PORT), scene.now_ms);
        scene.play(out);
        scene.run(2 * CONSENT_MS);
        assert_eq!(scene.progress(), Progress::Ready);
        scene.run(2 * CONSENT_MS);
        assert_eq!(scene.progress(), Progress::NeedsCode);
        assert_eq!(scene.house.wake_ms(), None);
    }

    #[test]
    fn a_button_is_a_key() {
        let mut scene = Scene::joined();
        for button in ["home", "back", "source", "autre"] {
            let out = scene.house.tapped(ID, button);
            scene.play(out);
        }
        assert_eq!(scene.keys, ["KEY_HOME", "KEY_RETURN", "KEY_SOURCE"]);
        // Une page web répond sur ce port.
        let out = scene.house.received(&line(ID, REMOTE_PORT), &[0xff; 20], 0);
        assert!(out.contains(&Output::Close(line(ID, REMOTE_PORT))));
    }
}
