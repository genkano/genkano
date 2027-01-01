//! Les appareils Bluetooth de la maison. Genkano n'a pas de radio : il passe par les
//! appareils ESPHome qui servent de relais (`bluetooth_proxy`). Toutes les extensions
//! partagent ces relais, car un relais ne parle qu'à un seul programme à la fois.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use genkano_esphome::bluetooth::{self as radio, Advert, BluetoothAddress, Characteristics, Relayed};
use genkano_esphome::session::Message;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};

use crate::esphome::{EsphomeBoard, EsphomeBoards, FIRST_RETRY, LONGEST_RETRY, Task, exchange, greeted};
use crate::manifest::InvalidManifest;
use crate::peers::Peers;
use crate::runtime::bindings::genkano::extension::types;

/// Les fabricants que peut demander une fiche.
const MAX_MAKERS: usize = 8;
/// La plus longue valeur écrite, celle que permet le Bluetooth.
pub(crate) const MAX_VALUE: usize = 512;

const INCOMING: usize = 64;
const OUTGOING: usize = 32;
const CLOCK: Duration = Duration::from_secs(1);
/// Les relais restent joints un moment : un appareil éteint est cherché souvent.
const LINGER: Duration = Duration::from_secs(300);
/// Un appareil présent s'annonce plusieurs fois par minute.
const RECENT: Duration = Duration::from_secs(15);
const FORGET: Duration = Duration::from_secs(120);
const MAX_HEARD: usize = 1_000;
/// Joindre un appareil prend une minute au plus, recherche comprise.
const SEEK: Duration = Duration::from_secs(20);
const CONNECT: Duration = Duration::from_secs(20);
const LIST: Duration = Duration::from_secs(15);

/// Un genre d'appareils Bluetooth, reconnu à ses fabricants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawNearby")]
pub struct Nearby {
    makers: BTreeSet<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNearby {
    makers: BTreeSet<u16>,
}

impl TryFrom<RawNearby> for Nearby {
    type Error = InvalidManifest;

    fn try_from(RawNearby { makers }: RawNearby) -> Result<Self, InvalidManifest> {
        if (1..=MAX_MAKERS).contains(&makers.len()) { Ok(Self { makers }) } else { Err(InvalidManifest::Bluetooth) }
    }
}

impl Nearby {
    /// Les numéros donnés aux fabricants par le Bluetooth SIG.
    pub fn makers(&self) -> &BTreeSet<u16> {
        &self.makers
    }

    /// Ce que dit un appareil, s'il est de ce genre.
    fn said(&self, makers: &BTreeMap<u16, Vec<u8>>) -> Vec<(u16, Vec<u8>)> {
        let ours = makers.iter().filter(|(company, _)| self.makers.contains(company));
        ours.map(|(company, said)| (*company, said.clone())).collect()
    }
}

/// Un appareil entendu par un relais.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothFound {
    /// Son adresse, qui ne change pas.
    pub address: BluetoothAddress,
    /// Le nom qu'il se donne.
    pub name: Option<String>,
}

/// Une suite d'échanges avec un appareil.
struct Caller {
    id: u64,
    peer: String,
    tell: mpsc::UnboundedSender<(String, u64, Heard)>,
}

enum Heard {
    Opened(Vec<(u16, Vec<u8>)>),
    Answered(Option<Vec<u8>>),
    Closed,
}

impl Caller {
    fn tell(&self, heard: Heard) {
        // L'extension arrêtée n'attend plus rien.
        let _ = self.tell.send((self.peer.clone(), self.id, heard));
    }
}

enum Ask {
    Join(BluetoothAddress, Nearby, Caller),
    Leave(u64),
    Read(u64, String),
    Write(u64, String, Vec<u8>),
    /// Écoute un moment pour une recherche.
    Listen(Duration),
    Found(Nearby, oneshot::Sender<Vec<BluetoothFound>>),
}

/// Les relais Bluetooth de la maison. Ils ne sont joints que si quelqu'un s'en sert.
#[derive(Clone)]
pub struct Bluetooth(Arc<Shared>);

struct Shared {
    asks: mpsc::UnboundedSender<Ask>,
    boards: watch::Receiver<EsphomeBoards>,
    callers: AtomicU64,
    _task: Task,
}

impl Bluetooth {
    /// Suit les relais parmi ces appareils ESPHome. À appeler dans le serveur en marche.
    pub fn new(boards: watch::Receiver<EsphomeBoards>) -> Self {
        let (asks, asked) = mpsc::unbounded_channel();
        let task = Task(tokio::spawn(run(boards.clone(), asked)));
        Self(Arc::new(Shared { asks, boards, callers: AtomicU64::new(1), _task: task }))
    }

    /// Un relais est peut-être là : la maison a un appareil ESPHome.
    pub fn has_boards(&self) -> bool {
        !self.0.boards.borrow().is_empty()
    }

    /// Les appareils de ce genre entendus pendant ce temps.
    pub async fn found(&self, nearby: &Nearby, time: Duration) -> Vec<BluetoothFound> {
        let (reply, found) = oneshot::channel();
        self.ask(Ask::Listen(time));
        sleep(time).await;
        self.ask(Ask::Found(nearby.clone(), reply));
        found.await.unwrap_or_default()
    }

    fn ask(&self, ask: Ask) {
        // La tâche vit aussi longtemps que cette valeur.
        let _ = self.0.asks.send(ask);
    }
}

/// Ce qu'une extension reçoit pour joindre ses appareils Bluetooth.
#[derive(Clone)]
pub struct BluetoothSetup {
    /// Les relais de la maison.
    pub air: Bluetooth,
    /// Ses appareils, dont la liste peut changer. Leur adresse est celle du Bluetooth.
    pub list: watch::Receiver<Peers>,
}

struct Line {
    id: u64,
    open: bool,
    /// Une réponse est attendue.
    busy: bool,
}

/// Pourquoi un échange ne part pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unsent {
    Unknown,
    Offline,
    Busy,
}

/// Les connexions d'une extension. Elles se ferment quand cette valeur disparaît.
pub(crate) struct Connection {
    air: Bluetooth,
    list: watch::Receiver<Peers>,
    /// La liste ne changera plus.
    settled: bool,
    known: Option<Peers>,
    lines: BTreeMap<String, Line>,
    tell: mpsc::UnboundedSender<(String, u64, Heard)>,
    heard: mpsc::UnboundedReceiver<(String, u64, Heard)>,
    due: VecDeque<types::Event>,
}

impl Connection {
    pub(crate) fn new(BluetoothSetup { air, list }: BluetoothSetup) -> Self {
        // Chaque connexion n'attend qu'une réponse à la fois : la file reste courte.
        let (tell, heard) = mpsc::unbounded_channel();
        let (lines, due) = (BTreeMap::new(), VecDeque::new());
        Self { air, list, settled: false, known: None, lines, tell, heard, due }
    }

    fn address(&self, peer: &str) -> Option<BluetoothAddress> {
        self.known.as_ref()?.get(peer)?.host.parse().ok()
    }

    pub(crate) fn open(&mut self, peer: String, nearby: &Nearby) -> Result<(), Unsent> {
        let address = self.address(&peer).ok_or(Unsent::Unknown)?;
        self.close(&peer);
        let id = self.air.0.callers.fetch_add(1, Ordering::Relaxed);
        let caller = Caller { id, peer: peer.clone(), tell: self.tell.clone() };
        self.air.ask(Ask::Join(address, nearby.clone(), caller));
        self.lines.insert(peer, Line { id, open: false, busy: false });
        Ok(())
    }

    pub(crate) fn close(&mut self, peer: &str) {
        if let Some(line) = self.lines.remove(peer) {
            self.air.ask(Ask::Leave(line.id));
        }
    }

    pub(crate) fn read(&mut self, peer: &str, characteristic: String) -> Result<(), Unsent> {
        let id = self.occupy(peer)?;
        self.air.ask(Ask::Read(id, characteristic));
        Ok(())
    }

    pub(crate) fn write(&mut self, peer: &str, characteristic: String, data: Vec<u8>) -> Result<(), Unsent> {
        let id = self.occupy(peer)?;
        self.air.ask(Ask::Write(id, characteristic, data));
        Ok(())
    }

    fn occupy(&mut self, peer: &str) -> Result<u64, Unsent> {
        self.address(peer).ok_or(Unsent::Unknown)?;
        let line = self.lines.get_mut(peer).filter(|line| line.open).ok_or(Unsent::Offline)?;
        if std::mem::replace(&mut line.busy, true) { Err(Unsent::Busy) } else { Ok(line.id) }
    }

    /// Le prochain évènement. Peut être abandonné sans rien perdre.
    pub(crate) async fn next(&mut self) -> types::Event {
        loop {
            if self.known.is_none() {
                self.follow();
            }
            if let Some(event) = self.due.pop_front() {
                return event;
            }
            tokio::select! {
                changed = self.list.changed(), if !self.settled => match changed {
                    Ok(()) => self.follow(),
                    Err(_) => self.settled = true,
                },
                // L'expéditeur est gardé ici : la file ne se ferme pas.
                Some((peer, id, heard)) = self.heard.recv() => self.receive(peer, id, heard),
            }
        }
    }

    /// Annonce la liste, et ferme ce qui n'a plus lieu d'être.
    fn follow(&mut self) {
        let wanted = Peers::clone(&self.list.borrow_and_update());
        if self.known.as_ref() == Some(&wanted) {
            return;
        }
        let peers = wanted.iter().map(|(id, peer)| types::Peer { id: id.clone(), name: peer.name.clone() });
        self.due.push_back(types::Event::Peers(peers.collect()));
        self.known = Some(Arc::clone(&wanted));
        // L'adresse d'un appareil ajouté ne change pas : une autre en ferait un autre.
        let gone: Vec<_> = self.lines.keys().filter(|peer| !wanted.contains_key(*peer)).cloned().collect();
        for peer in gone {
            self.close(&peer);
        }
    }

    fn receive(&mut self, peer: String, id: u64, heard: Heard) {
        let Some(line) = self.lines.get_mut(&peer).filter(|line| line.id == id) else { return };
        self.due.push_back(match heard {
            Heard::Opened(makers) => {
                line.open = true;
                let announced = makers.into_iter().map(|(company, data)| types::BluetoothMaker { company, data });
                types::Event::BluetoothOpened(types::BluetoothOpened { peer, announced: announced.collect() })
            }
            Heard::Answered(value) => {
                line.busy = false;
                types::Event::BluetoothAnswered(types::BluetoothAnswer { peer, value })
            }
            Heard::Closed => {
                self.lines.remove(&peer);
                types::Event::BluetoothClosed(peer)
            }
        });
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        for line in self.lines.values() {
            self.air.ask(Ask::Leave(line.id));
        }
    }
}

/// Ce que dit un relais, et de quelle connexion cela vient.
type News = (String, u64, Said);

enum Said {
    Online,
    Message(Message),
    Offline,
}

struct Relay {
    board: EsphomeBoard,
    /// Un message d'une connexion remplacée est écarté.
    turn: u64,
    line: mpsc::Sender<Message>,
    _task: Task,
}

/// Un appareil entendu récemment.
struct Seen {
    kind: u32,
    name: Option<String>,
    makers: BTreeMap<u16, Vec<u8>>,
    /// La force du signal à chaque relais, et quand.
    relays: BTreeMap<String, (i32, Instant)>,
}

impl Seen {
    fn last(&self) -> Option<Instant> {
        self.relays.values().map(|(_, at)| *at).max()
    }
}

enum Stage {
    /// Attend que l'appareil s'annonce.
    Seeking,
    Connecting(String),
    Listing(String, Characteristics),
    /// Joint, avec un échange en cours ou non.
    Ready(String, Characteristics),
}

impl Stage {
    fn relay(&self) -> Option<&String> {
        match self {
            Self::Seeking => None,
            Self::Connecting(relay) | Self::Listing(relay, _) | Self::Ready(relay, _) => Some(relay),
        }
    }
}

struct Link {
    caller: Caller,
    nearby: Nearby,
    stage: Stage,
    /// Au-delà, l'appareil est perdu. Un appareil joint n'en a pas.
    until: Option<Instant>,
}

async fn run(mut boards: watch::Receiver<EsphomeBoards>, mut asked: mpsc::UnboundedReceiver<Ask>) {
    let (sender, mut news) = mpsc::channel(INCOMING);
    let mut air = Air { news: sender, ..Air::new() };
    let mut clock = interval(CLOCK);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut settled = false;
    loop {
        tokio::select! {
            ask = asked.recv() => match ask {
                Some(ask) => air.ask(ask),
                None => return,
            },
            changed = boards.changed(), if !settled => settled = changed.is_err(),
            // L'expéditeur est gardé ici : la file ne se ferme pas.
            Some((relay, turn, said)) = news.recv() => air.said(&relay, turn, said),
            _ = clock.tick(), if air.is_awake() || !air.relays.is_empty() => air.tick(),
        }
        let wanted = EsphomeBoards::clone(&boards.borrow_and_update());
        air.tend(&wanted);
    }
}

struct Air {
    relays: BTreeMap<String, Relay>,
    seen: BTreeMap<BluetoothAddress, Seen>,
    links: BTreeMap<BluetoothAddress, Link>,
    /// Les relais restent joints jusque-là.
    until: Instant,
    turn: u64,
    news: mpsc::Sender<News>,
}

impl Air {
    fn new() -> Self {
        let (relays, seen, links) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        Self { relays, seen, links, until: Instant::now(), turn: 0, news: mpsc::channel(1).0 }
    }

    fn is_awake(&self) -> bool {
        !self.links.is_empty() || self.until > Instant::now()
    }

    /// Joint les relais s'ils servent, et quitte ceux qui ne servent plus.
    fn tend(&mut self, boards: &EsphomeBoards) {
        let awake = self.is_awake();
        let gone = |address: &String, relay: &mut Relay| !awake || boards.get(address) != Some(&relay.board);
        let old: Vec<_> = self.relays.extract_if(.., gone).map(|(address, _)| address).collect();
        for address in old {
            self.lose(&address);
        }
        if !awake {
            self.seen.clear();
            return;
        }
        for (address, board) in &**boards {
            if self.relays.contains_key(address) {
                continue;
            }
            self.turn += 1;
            let (line, outgoing) = mpsc::channel(OUTGOING);
            let relaying = relay(address.clone(), self.turn, board.clone(), self.news.clone(), outgoing);
            let task = Task(tokio::spawn(relaying));
            self.relays.insert(address.clone(), Relay { board: board.clone(), turn: self.turn, line, _task: task });
        }
    }

    fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Join(address, nearby, caller) => {
                // Un appareil Bluetooth n'accepte qu'une connexion.
                self.end(address);
                let until = Some(Instant::now() + SEEK);
                self.links.insert(address, Link { caller, nearby, stage: Stage::Seeking, until });
            }
            Ask::Leave(id) => {
                let left = self.links.iter().find(|(_, link)| link.caller.id == id).map(|(address, _)| *address);
                if let Some(address) = left {
                    self.leave(address);
                }
            }
            Ask::Read(id, wanted) => self.exchange(id, &wanted, |address, one| (radio::read(address, one), false)),
            Ask::Write(id, wanted, data) => self.exchange(id, &wanted, |address, one| {
                // Sans confirmation prévue, l'écriture n'a pas de suite.
                (radio::write(address, one, &data), !one.confirms())
            }),
            Ask::Listen(time) => self.stay(time),
            Ask::Found(nearby, reply) => {
                let now = Instant::now();
                let near = self.seen.iter().filter(|(_, seen)| seen.last().is_some_and(|at| now - at < FORGET));
                let ours = near.filter(|(_, seen)| !nearby.said(&seen.makers).is_empty());
                let found = ours.map(|(address, seen)| BluetoothFound { address: *address, name: seen.name.clone() });
                let _ = reply.send(found.collect());
            }
        }
    }

    fn stay(&mut self, time: Duration) {
        self.until = self.until.max(Instant::now() + time + LINGER);
    }

    /// Fait partir un échange. L'échec se dit comme une réponse vide.
    fn exchange(
        &mut self,
        id: u64,
        wanted: &str,
        ask: impl Fn(BluetoothAddress, radio::Characteristic) -> (Message, bool),
    ) {
        let Some((address, link)) = self.links.iter().find(|(_, link)| link.caller.id == id) else { return };
        let Stage::Ready(relay, values) = &link.stage else { return };
        let Some(one) = values.get(&wanted.to_ascii_lowercase()) else {
            return link.caller.tell(Heard::Answered(None));
        };
        let (message, done) = ask(*address, *one);
        let sent = self.relays.get(relay).is_some_and(|relay| relay.line.try_send(message).is_ok());
        if done || !sent {
            link.caller.tell(Heard::Answered(sent.then(Vec::new)));
        }
    }

    fn send(&self, relay: &str, message: Message) -> bool {
        self.relays.get(relay).is_some_and(|relay| relay.line.try_send(message).is_ok())
    }

    /// Quitte un appareil sans rien dire à son extension.
    fn leave(&mut self, address: BluetoothAddress) -> Option<Link> {
        let link = self.links.remove(&address)?;
        if let Some(relay) = link.stage.relay() {
            self.send(relay, radio::disconnect(address));
        }
        self.stay(Duration::ZERO);
        Some(link)
    }

    fn end(&mut self, address: BluetoothAddress) {
        if let Some(link) = self.leave(address) {
            link.caller.tell(Heard::Closed);
        }
    }

    /// Un relais est perdu : ses appareils aussi.
    fn lose(&mut self, relay: &str) {
        for seen in self.seen.values_mut() {
            seen.relays.remove(relay);
        }
        let lost = |_: &BluetoothAddress, link: &mut Link| link.stage.relay().is_some_and(|own| own == relay);
        for (_, link) in self.links.extract_if(.., lost) {
            link.caller.tell(Heard::Closed);
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.seen.retain(|address, seen| {
            self.links.contains_key(address) || seen.last().is_some_and(|at| now - at < FORGET)
        });
        let late = self.links.iter().filter(|(_, link)| link.until.is_some_and(|until| until <= now));
        for address in late.map(|(address, _)| *address).collect::<Vec<_>>() {
            self.end(address);
        }
        // Attendre le prochain battement laisse le temps à chaque relais d'entendre.
        for (address, link) in &mut self.links {
            let (Stage::Seeking, Some(seen)) = (&link.stage, self.seen.get(address)) else { continue };
            if link.nearby.said(&seen.makers).is_empty() {
                continue;
            }
            let near = seen.relays.iter().filter(|(_, (_, at))| now - *at < RECENT);
            let Some((best, _)) = near.max_by_key(|(_, (strength, _))| *strength) else { continue };
            let line = self.relays.get(best).map(|relay| &relay.line);
            if line.is_some_and(|line| line.try_send(radio::connect(*address, seen.kind)).is_ok()) {
                link.stage = Stage::Connecting(best.clone());
                link.until = Some(now + CONNECT);
            }
        }
    }

    fn said(&mut self, relay: &str, turn: u64, said: Said) {
        if self.relays.get(relay).is_none_or(|known| known.turn != turn) {
            return;
        }
        match said {
            Said::Online => drop(self.send(relay, radio::listen())),
            Said::Offline => self.lose(relay),
            Said::Message((kind, payload)) => {
                if let Some(said) = radio::relayed(kind, &payload) {
                    self.relayed(relay, said);
                }
            }
        }
    }

    fn relayed(&mut self, relay: &str, said: Relayed) {
        if let Relayed::Heard(adverts) = said {
            for advert in adverts {
                self.hear(relay, advert);
            }
            return;
        }
        let (Relayed::Linked(address, _)
        | Relayed::Listed(address, _)
        | Relayed::ListDone(address)
        | Relayed::Read(address, _)
        | Relayed::Written(address)
        | Relayed::Refused(address)) = said
        else {
            return;
        };
        let ours = |link: &&mut Link| link.stage.relay().is_some_and(|own| own == relay);
        let Some(link) = self.links.get_mut(&address).filter(ours) else { return };
        match (said, &mut link.stage) {
            (Relayed::Linked(_, true), Stage::Connecting(_)) => {
                link.stage = Stage::Listing(relay.to_owned(), Characteristics::new());
                link.until = Some(Instant::now() + LIST);
                self.send(relay, radio::list(address));
            }
            (Relayed::Linked(_, false), _) => {
                if let Some(link) = self.links.remove(&address) {
                    link.caller.tell(Heard::Closed);
                }
                self.stay(Duration::ZERO);
            }
            (Relayed::Listed(_, more), Stage::Listing(_, values)) => values.extend(more),
            (Relayed::ListDone(_), Stage::Listing(_, values)) => {
                let values = std::mem::take(values);
                link.stage = Stage::Ready(relay.to_owned(), values);
                link.until = None;
                let said = self.seen.get(&address).map(|seen| link.nearby.said(&seen.makers));
                link.caller.tell(Heard::Opened(said.unwrap_or_default()));
            }
            (Relayed::Read(_, value), Stage::Ready(..)) => link.caller.tell(Heard::Answered(Some(value))),
            (Relayed::Written(_), Stage::Ready(..)) => link.caller.tell(Heard::Answered(Some(Vec::new()))),
            (Relayed::Refused(_), Stage::Ready(..)) => link.caller.tell(Heard::Answered(None)),
            (Relayed::Refused(_), _) => self.end(address),
            _ => {}
        }
    }

    fn hear(&mut self, relay: &str, Advert { address, kind, strength, name, makers }: Advert) {
        let full = self.seen.len() >= MAX_HEARD && !self.links.contains_key(&address);
        if full && !self.seen.contains_key(&address) {
            return;
        }
        let fresh = || Seen { kind, name: None, makers: BTreeMap::new(), relays: BTreeMap::new() };
        let seen = self.seen.entry(address).or_insert_with(fresh);
        seen.kind = kind;
        // Le nom et le fabricant arrivent souvent dans deux annonces.
        seen.name = name.or_else(|| seen.name.take());
        seen.makers.extend(makers);
        // Un appareil bavard ne remplit pas la mémoire de numéros de fabricant.
        while seen.makers.len() > MAX_MAKERS {
            seen.makers.pop_first();
        }
        seen.relays.insert(relay.to_owned(), (strength, Instant::now()));
    }
}

/// Garde la connexion d'un relais, et recommence aussi longtemps qu'il le faut.
async fn relay(
    address: String,
    turn: u64,
    board: EsphomeBoard,
    news: mpsc::Sender<News>,
    mut outgoing: mpsc::Receiver<Message>,
) {
    let mut retry = FIRST_RETRY;
    loop {
        // Une demande d'avant la coupure n'a plus de sens.
        while outgoing.try_recv().is_ok() {}
        match greeted(&board).await {
            Ok((channel, identity)) if identity.address == address => {
                retry = FIRST_RETRY;
                let named = |said| (address.clone(), turn, said);
                if news.send(named(Said::Online)).await.is_err() {
                    return;
                }
                let reason = exchange(channel, &news, |message| named(Said::Message(message)), &mut outgoing).await;
                tracing::debug!(appareil = address, %reason, "relais Bluetooth perdu");
                if news.send(named(Said::Offline)).await.is_err() {
                    return;
                }
            }
            Ok(_) => tracing::debug!(appareil = address, "un autre appareil répond à cette adresse"),
            Err(reason) => tracing::debug!(appareil = address, %reason, "relais Bluetooth injoignable"),
        }
        sleep(retry).await;
        retry = (retry * 2).min(LONGEST_RETRY);
    }
}

#[cfg(test)]
#[path = "../tests/relay/mod.rs"]
mod relay;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use genkano_esphome::bluetooth::simulated::{Asked, advert, answer, linked, listed};
    use tokio::time::timeout;

    use super::*;
    use crate::peers::Peer;

    const ADDRESS: u64 = 0xc0ff_ee00_1122;
    const WRITTEN: &str = "c0:ff:ee:00:11:22";
    const VALUE: &str = "5a401524-ab2e-2548-c435-08c300000710";
    const SECRET: &str = "5a401525-ab2e-2548-c435-08c300000710";
    const HANDLE: u64 = 12;

    #[derive(Default)]
    struct Device {
        value: Vec<u8>,
        /// Les appareils joints, et par quel relais.
        joined: Vec<&'static str>,
        left: usize,
        cut: bool,
    }

    /// Un relais qui entend l'appareil avec cette force.
    async fn board(mac: &'static str, strength: i32, device: &Arc<Mutex<Device>>) -> EsphomeBoard {
        let device = Arc::clone(device);
        let port = super::relay::relay(mac, move |asked| {
            let mut device = device.lock().unwrap();
            match asked {
                Asked::Listen if std::mem::take(&mut device.cut) => vec![(super::relay::CUT, Vec::new())],
                Asked::Listen => {
                    vec![advert(ADDRESS, strength, "BlueFrog", 171, &[0x2a]), advert(7, strength, "Montre", 76, &[1])]
                }
                Asked::Link(address, true) => {
                    device.joined.push(mac);
                    vec![linked(address, true)]
                }
                Asked::Link(address, false) => {
                    device.left += 1;
                    vec![linked(address, false)]
                }
                Asked::List(address) => listed(address, &[(VALUE.into(), HANDLE as u32), (SECRET.into(), 13)]).into(),
                Asked::Read(address, HANDLE) => vec![answer(address, HANDLE, Ok(Some(&device.value)))],
                Asked::Write(address, HANDLE, value) => {
                    device.value = value;
                    vec![answer(address, HANDLE, Ok(None))]
                }
                Asked::Read(address, handle) | Asked::Write(address, handle, _) => {
                    vec![answer(address, handle, Err(()))]
                }
            }
        });
        EsphomeBoard { host: "127.0.0.1".into(), port: port.await, key: None }
    }

    fn jura() -> Nearby {
        serde_json::from_str(r#"{"makers":[171,172]}"#).unwrap()
    }

    fn peers(all: &[(&str, &str)]) -> Peers {
        let peer = |&(id, host): &(&str, &str)| (id.into(), Peer { host: host.into(), name: id.into() });
        Arc::new(all.iter().map(peer).collect())
    }

    async fn next(connection: &mut Connection) -> types::Event {
        timeout(Duration::from_secs(15), connection.next()).await.unwrap()
    }

    async fn answered(connection: &mut Connection) -> Option<Vec<u8>> {
        let types::Event::BluetoothAnswered(answer) = next(connection).await else { panic!() };
        answer.value
    }

    #[test]
    fn a_kind_of_devices_has_a_few_makers() {
        for wrong in [r#"{"makers":[]}"#, r#"{"makers":[1,2,3,4,5,6,7,8,9]}"#, r#"{"makers":[1],"name":"a"}"#, "{}"] {
            assert!(serde_json::from_str::<Nearby>(wrong).is_err(), "{wrong}");
        }
    }

    #[tokio::test]
    async fn a_device_is_reached_by_the_nearest_relay() {
        let device = Arc::new(Mutex::new(Device::default()));
        let (far, near) = ("7c:9e:bd:00:00:01", "7c:9e:bd:00:00:02");
        let boards = [(far, board(far, -90, &device).await), (near, board(near, -50, &device).await)];
        let boards = boards.into_iter().map(|(mac, board)| (mac.to_owned(), board)).collect();
        let (_boards, list) = watch::channel(Arc::new(boards));
        let air = Bluetooth::new(list);
        let found = air.found(&jura(), Duration::from_secs(2)).await;
        let expected = BluetoothFound { address: WRITTEN.parse().unwrap(), name: Some("BlueFrog".into()) };
        assert_eq!(found, [expected]);

        let (sender, list) = watch::channel(peers(&[("1", WRITTEN), ("2", "00:00:00:00:00:07")]));
        let mut connection = Connection::new(BluetoothSetup { air: air.clone(), list });
        assert_eq!(connection.open("1".into(), &jura()), Err(Unsent::Unknown));
        assert!(matches!(next(&mut connection).await, types::Event::Peers(all) if all.len() == 2));
        assert_eq!(connection.read("1", VALUE.into()), Err(Unsent::Offline));
        connection.open("1".into(), &jura()).unwrap();
        let types::Event::BluetoothOpened(opened) = next(&mut connection).await else { panic!() };
        assert_eq!((opened.announced[0].company, opened.announced[0].data.as_slice()), (171, &[0x2a][..]));
        assert_eq!(device.lock().unwrap().joined, [near]);

        connection.write("1", VALUE.to_uppercase(), vec![1, 2]).unwrap();
        assert_eq!(connection.read("1", VALUE.into()), Err(Unsent::Busy));
        assert_eq!(answered(&mut connection).await, Some(Vec::new()));
        connection.read("1", VALUE.into()).unwrap();
        assert_eq!(answered(&mut connection).await, Some(vec![1, 2]));
        for refused in [SECRET, "nothing"] {
            connection.read("1", refused.into()).unwrap();
            assert_eq!(answered(&mut connection).await, None);
        }

        // Un relais perdu perd l'appareil, et on peut le joindre de nouveau.
        device.lock().unwrap().cut = true;
        loop {
            match timeout(Duration::from_millis(1_500), connection.next()).await {
                Ok(types::Event::BluetoothClosed(peer)) => break assert_eq!(peer, "1"),
                Ok(_) => panic!(),
                // L'autre relais a été coupé à la place.
                Err(_) => device.lock().unwrap().cut = true,
            }
        }
        connection.open("1".into(), &jura()).unwrap();
        assert!(matches!(next(&mut connection).await, types::Event::BluetoothOpened(_)));

        // Un appareil retiré est quitté.
        sender.send(peers(&[])).unwrap();
        assert!(matches!(next(&mut connection).await, types::Event::Peers(all) if all.is_empty()));
        timeout(Duration::from_secs(5), async {
            while device.lock().unwrap().left == 0 {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn another_maker_or_a_silent_device_is_never_reached() {
        let (_boards, list) = watch::channel(EsphomeBoards::default());
        let air = Bluetooth::new(list);
        assert!(!air.has_boards());
        let (_sender, list) = watch::channel(peers(&[("1", WRITTEN), ("2", "salon.local")]));
        let mut connection = Connection::new(BluetoothSetup { air, list });
        assert!(matches!(next(&mut connection).await, types::Event::Peers(_)));
        assert_eq!(connection.open("2".into(), &jura()), Err(Unsent::Unknown));
        connection.open("1".into(), &jura()).unwrap();
        let event = timeout(SEEK * 2, connection.next()).await.unwrap();
        assert!(matches!(event, types::Event::BluetoothClosed(peer) if peer == "1"));
    }

    #[tokio::test]
    async fn a_watch_is_not_a_coffee_machine() {
        let (sender, _news) = mpsc::channel(8);
        let mut air = Air { news: sender, ..Air::new() };
        let (line, mut sent) = mpsc::channel(8);
        let board = EsphomeBoard { host: "relais".into(), port: 1, key: None };
        let task = Task(tokio::spawn(async {}));
        air.relays.insert("relais".into(), Relay { board, turn: 1, line, _task: task });
        let (tell, mut told) = mpsc::unbounded_channel();
        let address = BluetoothAddress::from(7);
        air.ask(Ask::Join(address, jura(), Caller { id: 1, peer: "1".into(), tell: tell.clone() }));
        air.said("relais", 1, Said::Message(advert(7, -40, "Montre", 76, &[1])));
        air.tick();
        assert!(sent.try_recv().is_err());
        // La même adresse, demandée par une autre, prend la place de la première.
        air.ask(Ask::Join(address, jura(), Caller { id: 2, peer: "1".into(), tell }));
        assert!(matches!(told.try_recv(), Ok((_, 1, Heard::Closed))));
        air.said("relais", 1, Said::Message(advert(7, -40, "BlueFrog", 171, &[1])));
        air.tick();
        assert!(sent.try_recv().is_ok());
        // Un message d'un relais remplacé ne compte pas.
        air.said("relais", 0, Said::Offline);
        assert!(told.try_recv().is_err());
        air.said("relais", 1, Said::Offline);
        assert!(matches!(told.try_recv(), Ok((_, 2, Heard::Closed))));
    }
}
