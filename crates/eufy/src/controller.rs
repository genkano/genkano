use std::collections::{BTreeMap, BTreeSet};

use genkano_model::{Command, Device, DeviceId, Percent, State, Vacuum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account::APP;
use crate::map::{self, Outline, Piece, Room, Rooms};
use crate::robot::{
    Activity, BATTERY, CONTROL, Listed, Points, STATION, STATUS, Water, activity, battery, order, read, refusal, water,
};
use crate::{Account, Lost, Reply, Request};

/// Entre deux lectures de la liste : un nouvel aspirateur est rare.
const LIST_MS: u64 = 6 * 60 * 60_000;
const FIRST_RETRY_MS: u64 = 30_000;
const LONGEST_RETRY_MS: u64 = 60 * 60_000;
/// Un aspirateur annonce ses changements. Il est aussi interrogé, pour savoir s'il répond.
const ASK_MS: u64 = 5 * 60_000;
/// Sans réponse, il est interrogé plus tôt.
const ASK_AGAIN_MS: u64 = 30_000;
/// Questions sans réponse avant de dire qu'il ne répond plus.
const SILENCES: u32 = 3;
const MAX_ROBOTS: usize = 20;

const REFUSED: &str = "l'aspirateur refuse la commande";
const GONE: &str = "cet aspirateur n'est plus dans le compte eufy";
const OFFLINE: &str = "eufy ne répond pas";
const SILENT: &str = "l'aspirateur ne répond pas";
/// L'hôte attend dix secondes la suite d'un réglage.
const START_MS: u64 = 8_000;
/// Valeurs différentes retenues d'un aspirateur, pour dire ce qu'il envoie.
const MAX_SEEN: usize = 12;

/// Ce qu'une demande au service attend en retour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Call {
    /// Les appareils du compte.
    List,
}

/// Ce qu'il faut faire après un évènement, dans cet ordre.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// La liste complète des appareils.
    Devices(Vec<Device>),
    /// La valeur d'un appareil. Elle confirme peut-être une commande.
    State(DeviceId, State),
    /// L'appareil est joignable, ou non.
    Available(DeviceId, bool),
    /// Envoie une demande au service.
    Fetch(Call, Request),
    /// Le service ne veut plus du jeton : reprendre la connexion avec [`Login::again`](crate::Login::again).
    Renew,
    /// Suit ce sujet du courtier.
    Subscribe(String),
    /// Écrit sur ce sujet du courtier.
    Publish(String, Vec<u8>),
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande n'est pas partie, ou l'aspirateur l'a refusée.
    Failed(u64, String),
    /// Les réglages de tous les aspirateurs qui en ont, à la place des précédents.
    Panels(Vec<Panel>),
    /// L'eau de sa base. Ce qui manque n'est pas connu.
    Water(DeviceId, Water),
    /// Cette pièce est choisie pour le prochain nettoyage, ou ne l'est plus.
    Chosen(DeviceId, u32, bool),
    /// La pièce où l'aspirateur se trouve, si elle est connue.
    Here(DeviceId, Option<String>),
    /// La demande faite par un réglage a réussi, ou pourquoi elle a échoué.
    Adjusted(u64, Result<(), String>),
    /// Ce que rend [`Controller::saved`] a changé.
    Save,
    /// À écrire dans le journal.
    Warning(String),
}

/// Ce qui se règle ou se lit sur un aspirateur, en plus de son état.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    /// L'aspirateur.
    pub device: DeviceId,
    /// Ses pièces, si elles sont connues.
    pub rooms: Vec<Room>,
    /// Il dit l'eau propre qui reste.
    pub clean_water: bool,
    /// Il dit l'eau sale à vider.
    pub dirty_water: bool,
}

/// La liaison avec eufy, en mots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Ce qu'elle fait, ou ce qui l'empêche.
    pub state: String,
    /// Quelque chose l'empêche.
    pub trouble: bool,
    /// Combien d'aspirateurs la maison reçoit.
    pub devices: usize,
    /// Combien de leurs pièces sont connues.
    pub rooms: usize,
    /// La carte d'un aspirateur est arrivée.
    pub map: bool,
}

struct Known {
    listed: Listed,
    activity: Option<Activity>,
    battery: Option<Percent>,
    available: Option<bool>,
    ask_ms: u64,
    silences: u32,
    /// Il a répondu par le courtier.
    heard: bool,
    /// Les numéros des valeurs qu'il y a envoyées.
    seen: BTreeSet<u16>,
    /// Son dernier état ne se lit pas.
    unreadable: bool,
    /// La dernière commande partie, avec son numéro chez l'aspirateur.
    ordered: Option<(u32, u64)>,
    rooms: Option<Rooms>,
    /// Les pièces choisies, dans l'ordre où elles sont montrées.
    chosen: BTreeSet<u32>,
    outline: Option<Outline>,
    place: Option<(i64, i64)>,
    water: Water,
    /// La pièce dite à la maison.
    here: Option<Option<u32>>,
    /// Le nettoyage de pièces qui attend une réponse : son numéro chez l'aspirateur, celui
    /// de la demande, et jusqu'à quand attendre.
    starting: Option<(u32, u64, u64)>,
}

/// Ce que la personne touche dans les réglages d'un aspirateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// Choisir cette pièce, ou non.
    Room(u32, bool),
    /// Nettoyer les pièces choisies.
    Clean,
}

impl Known {
    fn new(listed: Listed) -> Self {
        Self {
            listed,
            activity: None,
            battery: None,
            available: None,
            ask_ms: 0,
            silences: 0,
            heard: false,
            seen: BTreeSet::new(),
            unreadable: false,
            ordered: None,
            rooms: None,
            chosen: BTreeSet::new(),
            outline: None,
            place: None,
            water: Water::default(),
            here: None,
            starting: None,
        }
    }

    /// Les sujets à suivre : ses réponses, puis sa carte.
    fn follow(&self, maps: bool) -> Vec<Output> {
        let answers = self.topic("res");
        let map = maps.then(|| answers.replacen("cmd/", "biz/", 1));
        [Some(answers), map].into_iter().flatten().map(Output::Subscribe).collect()
    }

    fn topic(&self, end: &str) -> String {
        format!("cmd/{APP}/{}/{}/{end}", self.listed.model, self.listed.serial)
    }

    fn available(&mut self, online: bool, out: &mut Vec<Output>) {
        if self.available != Some(online)
            && let Some(id) = self.listed.id()
        {
            self.available = Some(online);
            out.push(Output::Available(id, online));
        }
    }

    /// Reprend les valeurs d'un aspirateur, et dit celles de la maison.
    fn told(&mut self, points: &Points, out: &mut Vec<Output>) {
        let Some(id) = self.listed.id() else { return };
        if let Some(number) = points.get(CONTROL).and_then(refusal)
            && let Some((_, order)) = self.ordered.take_if(|(known, _)| *known == number)
        {
            out.push(Output::Failed(order, REFUSED.into()));
        }
        if let Some(number) = points.get(CONTROL).and_then(refusal)
            && let Some((_, request, _)) = self.starting.take_if(|(known, ..)| *known == number)
        {
            out.push(Output::Adjusted(request, Err(REFUSED.into())));
        }
        if let Some(value) = points.get(STATUS) {
            match activity(value, self.activity) {
                Some(activity) => {
                    self.activity = Some(activity);
                    self.unreadable = false;
                    // Redite même sans changement : elle confirme peut-être une commande.
                    out.push(Output::State(id.clone(), State::Vacuum(activity.vacuum)));
                    if activity.vacuum == Vacuum::Cleaning
                        && let Some((_, request, _)) = self.starting.take()
                    {
                        out.push(Output::Adjusted(request, Ok(())));
                        // Le choix a servi.
                        let served = std::mem::take(&mut self.chosen);
                        out.extend(served.into_iter().map(|room| Output::Chosen(id.clone(), room, false)));
                    }
                }
                None => {
                    // Redit à chaque message, il remplirait le journal.
                    if !std::mem::replace(&mut self.unreadable, true) {
                        let start: String = value.to_string().chars().take(80).collect();
                        out.push(Output::Warning(format!("état d'un aspirateur illisible : {start}")));
                    }
                }
            }
        }
        if let Some(level) = points.get(BATTERY).and_then(battery)
            && self.battery != Some(level)
        {
            self.battery = Some(level);
            out.push(Output::State(id, State::Battery(level)));
        }
    }
}

impl Known {
    /// Retient les pièces. Rend vrai si elles changent.
    fn learn(&mut self, rooms: Rooms) -> bool {
        let changed = self.rooms.as_ref() != Some(&rooms);
        if changed {
            self.chosen.retain(|id| rooms.name(*id).is_some());
            self.rooms = Some(rooms);
        }
        changed
    }

    fn take(&mut self, piece: Piece) -> bool {
        match piece {
            Piece::Rooms(rooms) => return self.learn(rooms),
            Piece::Outline(outline) => self.outline = Some(outline),
            Piece::Position(place) => self.place = Some(place),
        }
        false
    }

    /// Dit à la maison la pièce où il se trouve, si elle change.
    fn locate(&mut self, out: &mut Vec<Output>) {
        let (Some(rooms), Some(id)) = (&self.rooms, self.listed.id()) else { return };
        let here = match (&self.outline, self.place) {
            (Some(outline), Some(place)) => outline.room(place, rooms),
            _ => None,
        };
        if self.here != Some(here) {
            self.here = Some(here);
            out.push(Output::Here(id, here.and_then(|here| rooms.name(here)).map(str::to_owned)));
        }
    }

    /// Retient l'eau de la base. Rend ce qui change, et vrai si un réglage apparaît.
    fn fill(&mut self, points: &Points) -> Option<bool> {
        let told = points.get(STATION).and_then(water)?;
        let before = self.water.clone();
        self.water = Water { clean: told.clean.or(before.clean.clone()), dirty: told.dirty.or(before.dirty.clone()) };
        let new = self.water.clean.is_some() != before.clean.is_some()
            || self.water.dirty.is_some() != before.dirty.is_some();
        (self.water != before).then_some(new)
    }

    fn panel(&self) -> Option<Panel> {
        let rooms = self.rooms.as_ref().map(|rooms| rooms.all.clone()).unwrap_or_default();
        let (clean_water, dirty_water) = (self.water.clean.is_some(), self.water.dirty.is_some());
        let shown = !rooms.is_empty() || clean_water || dirty_water;
        shown.then_some(Panel { device: self.listed.id()?, rooms, clean_water, dirty_water })
    }

    fn cleans(&self) -> bool {
        self.activity.is_some_and(|activity| activity.vacuum == Vacuum::Cleaning)
    }

    /// Pourquoi la maison ne sait pas ce que fait cet aspirateur.
    fn missing(&self) -> Option<String> {
        if self.activity.is_some() {
            return None;
        }
        Some(if self.unreadable {
            "L'aspirateur répond, mais son état ne se lit pas".into()
        } else if !self.heard {
            "Relié à eufy, mais l'aspirateur n'a pas encore répondu".into()
        } else {
            let seen: Vec<_> = self.seen.iter().map(u16::to_string).collect();
            let seen = if seen.is_empty() { "aucune".into() } else { seen.join(", ") };
            format!("L'aspirateur répond sans son état. Valeurs : {seen}")
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Memory {
    devices: Vec<Listed>,
    #[serde(default)]
    rooms: BTreeMap<String, Rooms>,
}

/// Suit les aspirateurs d'un compte eufy.
pub struct Controller {
    account: Account,
    /// Le nom de la connexion au courtier, quand il répond.
    client: Option<String>,
    /// Le compte est à relier de nouveau. Le courtier l'accepte peut-être encore.
    expired: bool,
    devices: BTreeMap<String, Known>,
    offered: Option<Vec<Device>>,
    listing: bool,
    /// Un jeton refusé se renouvelle une fois avant la prochaine lecture.
    renewed: bool,
    list_ms: u64,
    retry_ms: u64,
    trouble: Option<String>,
    /// Pourquoi le courtier ne répond pas, s'il a échoué.
    broker: Option<&'static str>,
    others: Vec<String>,
    linked: Option<Link>,
    sequence: u32,
    /// Suit aussi la carte. Si le courtier coupe avant tout message, il n'en veut peut-être pas :
    /// la connexion suivante s'en passe.
    maps: bool,
    /// Un message est arrivé depuis la connexion.
    heard: bool,
}

impl Controller {
    /// Reprend les aspirateurs déjà connus de ce compte.
    pub fn new(account: Account, saved: &[u8]) -> Self {
        let (devices, mut rooms) = serde_json::from_slice(saved)
            .map_or_else(|_| Default::default(), |Memory { devices, rooms }| (devices, rooms));
        let known = |listed: Listed| {
            let rooms = rooms.remove(&listed.serial);
            (listed.serial.clone(), Known { rooms, ..Known::new(listed) })
        };
        Self {
            account,
            client: None,
            expired: false,
            devices: devices.into_iter().take(MAX_ROBOTS).map(known).collect(),
            offered: None,
            listing: false,
            renewed: false,
            list_ms: 0,
            retry_ms: FIRST_RETRY_MS,
            trouble: None,
            broker: None,
            others: Vec::new(),
            linked: None,
            sequence: 0,
            maps: true,
            heard: false,
        }
    }

    /// Ce qui doit survivre à un redémarrage. Le compte se garde à part, en secret.
    pub fn saved(&self) -> Vec<u8> {
        let devices = self.devices.values().map(|known| known.listed.clone()).collect();
        let rooms = self.devices.iter().filter_map(|(serial, known)| Some((serial.clone(), known.rooms.clone()?)));
        serde_json::to_vec(&Memory { devices, rooms: rooms.collect() }).unwrap_or_default()
    }

    /// Le compte suivi.
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// Commence à suivre le compte.
    pub fn start(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.offer(&mut out);
        self.show(&mut out);
        self.advance(now_ms, &mut out);
        out
    }

    /// Le jeton est neuf. Un certificat différent sert à la prochaine connexion.
    pub fn renewed(&mut self, account: Account, now_ms: u64) -> Vec<Output> {
        self.account = account;
        self.expired = false;
        self.list_ms = now_ms;
        self.timer(now_ms)
    }

    /// Le jeton n'a pas pu être renouvelé. `refused` dit que le compte est à relier.
    pub fn stale(&mut self, refused: bool, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.expired = refused;
        if !refused {
            self.failed(OFFLINE, now_ms, &mut out);
        }
        out
    }

    /// Le courtier répond, sous ce nom de connexion.
    pub fn connected(&mut self, client: String, now_ms: u64) -> Vec<Output> {
        self.client = Some(client);
        self.broker = None;
        self.heard = false;
        let mut out: Vec<_> = self.devices.values().flat_map(|known| known.follow(self.maps)).collect();
        for known in self.devices.values_mut() {
            (known.ask_ms, known.silences) = (now_ms, 0);
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// Le courtier ne répond plus, ou pas, et pourquoi.
    pub fn disconnected(&mut self, reason: &'static str) -> Vec<Output> {
        if self.client.take().is_some() && !self.heard {
            self.maps = !self.maps;
        }
        let mut out = Vec::new();
        if self.broker.replace(reason) != Some(reason) {
            out.push(Output::Warning(reason.into()));
        }
        for known in self.devices.values_mut() {
            known.ordered = None;
            if let Some((_, request, _)) = known.starting.take() {
                out.push(Output::Adjusted(request, Err(OFFLINE.into())));
            }
            known.available(false, &mut out);
        }
        out
    }

    /// Une commande de la maison.
    pub fn command(&mut self, number: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Failed(number, reason.into())];
        let (Some(known), Command::SetVacuum(asked)) = (self.devices.get_mut(device.as_str()), command) else {
            return failed(GONE);
        };
        let Some(client) = &self.client else { return failed(OFFLINE) };
        if known.available == Some(false) {
            return failed(SILENT);
        }
        let expected = command.target_state();
        let sent = Output::Sent(number, expected);
        // Il y est déjà, ou l'a déjà fait : rien ne changera pour le confirmer.
        let current = known.activity.map(|activity| State::Vacuum(activity.vacuum));
        if current == Some(expected) {
            return vec![sent, Output::State(device.clone(), expected)];
        }
        if current == Some(State::Vacuum(Vacuum::Docked)) && expected == State::Vacuum(Vacuum::Paused) {
            return failed("l'aspirateur est à sa base");
        }
        self.sequence = self.sequence.wrapping_add(1);
        let sequence = signature(self.sequence, now_ms);
        known.ordered = Some((sequence, number));
        let started = known.activity.is_some_and(|activity| activity.started);
        let data = json!({CONTROL: order(asked, started, sequence)});
        vec![sent, message(known, client, &self.account, 2, &data, self.sequence, now_ms)]
    }

    /// La personne touche un réglage de l'aspirateur.
    pub fn adjust(&mut self, request: u64, device: &DeviceId, touch: Touch, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Adjusted(request, Err(reason.into()))];
        let Some(known) = self.devices.get_mut(device.as_str()) else { return failed(GONE) };
        let Some(rooms) = &known.rooms else { return failed("les pièces ne sont pas encore connues") };
        let Touch::Room(room, chosen) = touch else { return self.clean(request, device, now_ms) };
        if rooms.name(room).is_none() {
            return failed("cette pièce n'est plus sur la carte");
        }
        if chosen {
            known.chosen.insert(room);
        } else {
            known.chosen.remove(&room);
        }
        vec![Output::Adjusted(request, Ok(())), Output::Chosen(device.clone(), room, chosen)]
    }

    fn clean(&mut self, request: u64, device: &DeviceId, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Adjusted(request, Err(reason.into()))];
        let Some(known) = self.devices.get_mut(device.as_str()) else { return failed(GONE) };
        let Some(client) = &self.client else { return failed(OFFLINE) };
        if known.available == Some(false) {
            return failed(SILENT);
        }
        if known.cleans() || known.starting.is_some() {
            return failed("l'aspirateur nettoie déjà");
        }
        let Some(rooms) = &known.rooms else { return failed(GONE) };
        let chosen: Vec<_> = rooms.all.iter().map(|room| room.id).filter(|id| known.chosen.contains(id)).collect();
        if chosen.is_empty() {
            return failed("aucune pièce n'est choisie");
        }
        self.sequence = self.sequence.wrapping_add(1);
        let sequence = signature(self.sequence, now_ms);
        let data = json!({CONTROL: map::order(rooms.map, &chosen, sequence)});
        known.starting = Some((sequence, request, now_ms.saturating_add(START_MS)));
        vec![message(known, client, &self.account, 2, &data, self.sequence, now_ms)]
    }

    /// Un message du courtier.
    pub fn message(&mut self, topic: &str, payload: &[u8], now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let serial = topic.split('/').nth(3).unwrap_or_default();
        let Some(known) = self.devices.get_mut(serial) else { return out };
        self.heard = true;
        if topic.starts_with("biz/") {
            let Some(piece) = map::piece(payload) else { return out };
            let learned = known.take(piece);
            if learned {
                out.push(Output::Save);
                self.show(&mut out);
            } else {
                known.locate(&mut out);
            }
            return out;
        }
        let Some(points) = serde_json::from_slice(payload).ok().and_then(|whole| points(whole, 0)) else {
            out.push(Output::Warning("message d'un aspirateur illisible".into()));
            return out;
        };
        known.silences = 0;
        known.heard = true;
        for number in points.keys().filter_map(|number| number.parse().ok()) {
            if known.seen.len() < MAX_SEEN {
                known.seen.insert(number);
            }
        }
        known.ask_ms = now_ms.saturating_add(ASK_MS);
        known.available(true, &mut out);
        let before = known.cleans();
        known.told(&points, &mut out);
        // Un nettoyage commence : sa position devient utile.
        if known.cleans() && !before && self.maps {
            known.ask_ms = now_ms;
        }
        let learned = points.get(map::ROOMS).and_then(map::table).is_some_and(|rooms| known.learn(rooms));
        let filled = known.fill(&points);
        if learned {
            out.push(Output::Save);
        }
        if learned || filled == Some(true) {
            self.show(&mut out);
        } else if filled.is_some()
            && let Some(id) = known.listed.id()
        {
            out.push(Output::Water(id, known.water.clone()));
        }
        out
    }

    /// Montre les réglages de tous les aspirateurs, puis ce qui en est connu.
    fn show(&mut self, out: &mut Vec<Output>) {
        let panels: Vec<_> = self.devices.values().filter_map(Known::panel).collect();
        if panels.is_empty() {
            return;
        }
        out.push(Output::Panels(panels));
        for known in self.devices.values_mut() {
            let Some(Panel { device, rooms, .. }) = known.panel() else { continue };
            let chosen = |room: Room| Output::Chosen(device.clone(), room.id, known.chosen.contains(&room.id));
            out.extend(rooms.into_iter().map(chosen));
            if known.water != Water::default() {
                out.push(Output::Water(device, known.water.clone()));
            }
            known.here = None;
            known.locate(out);
        }
    }

    /// Du temps a passé.
    pub fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.advance(now_ms, &mut out);
        out
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> Option<u64> {
        let list = (!self.listing && !self.expired).then_some(self.list_ms);
        let asks = self.devices.values().filter(|_| self.client.is_some()).map(|known| known.ask_ms);
        let starts = self.devices.values().filter_map(|known| known.starting.map(|(.., until_ms)| until_ms));
        list.into_iter().chain(asks).chain(starts).min()
    }

    fn advance(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if !self.listing && !self.expired && now_ms >= self.list_ms {
            self.listing = true;
            out.push(Output::Fetch(Call::List, self.account.list()));
        }
        for known in self.devices.values_mut() {
            if let Some((_, request, _)) = known.starting.take_if(|(.., until_ms)| now_ms >= *until_ms) {
                out.push(Output::Adjusted(request, Err("l'aspirateur n'a pas confirmé le nettoyage".into())));
            }
        }
        let Some(client) = &self.client else { return };
        for known in self.devices.values_mut().filter(|known| now_ms >= known.ask_ms) {
            if known.silences >= SILENCES {
                known.available(false, out);
            }
            let wait = if known.silences >= SILENCES { ASK_MS } else { ASK_AGAIN_MS };
            known.ask_ms = now_ms.saturating_add(wait);
            known.silences += 1;
            self.sequence = self.sequence.wrapping_add(1);
            out.push(message(known, client, &self.account, 3, &json!({}), self.sequence, now_ms));
            if self.maps && (known.cleans() || known.rooms.is_none() || known.outline.is_none()) {
                for value in map::watch(now_ms) {
                    self.sequence = self.sequence.wrapping_add(1);
                    let data = json!({STATUS: value});
                    out.push(message(known, client, &self.account, 2, &data, self.sequence, now_ms));
                }
            }
        }
    }

    /// La réponse à une demande.
    pub fn answered(&mut self, call: Call, reply: Result<Reply, Lost>, now_ms: u64) -> Vec<Output> {
        let Call::List = call;
        let mut out = Vec::new();
        self.listing = false;
        let Ok(Reply { status, body }) = reply else {
            self.failed(OFFLINE, now_ms, &mut out);
            return out;
        };
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        if status == 401 || answer["code"] == 401 {
            // Relu aussitôt avec un jeton neuf. S'il est refusé aussi, c'est une panne.
            if std::mem::replace(&mut self.renewed, true) {
                self.failed("eufy refuse de donner la liste des appareils", now_ms, &mut out);
            } else {
                self.list_ms = u64::MAX;
                out.push(Output::Renew);
            }
            return out;
        }
        let found = if status == 200 { read(&answer["data"]) } else { None };
        let Some((found, others)) = found else {
            self.failed("la liste des appareils eufy est illisible", now_ms, &mut out);
            return out;
        };
        self.renewed = false;
        (self.trouble, self.retry_ms) = (None, FIRST_RETRY_MS);
        self.list_ms = now_ms.saturating_add(LIST_MS);
        if others != self.others {
            out.push(Output::Warning(format!("appareils eufy pas encore suivis : {}", others.join(", "))));
            self.others = others;
        }
        let mut before = std::mem::take(&mut self.devices);
        let (mut told, mut learned) = (Vec::new(), false);
        for (listed, points) in found.into_iter().take(MAX_ROBOTS) {
            let known = before.remove(&listed.serial);
            let new = known.is_none();
            let mut known = known.unwrap_or_else(|| Known::new(listed.clone()));
            known.listed = listed;
            if new {
                known.ask_ms = now_ms;
                if self.client.is_some() {
                    told.extend(known.follow(self.maps));
                }
            }
            // Le courtier sait mieux que la liste ce que l'aspirateur fait.
            if known.activity.is_none() {
                known.told(&points, &mut told);
            }
            if self.broker.is_some() {
                known.available(false, &mut told);
            }
            learned |= known.fill(&points).is_some();
            if let Some(rooms) = points.get(map::ROOMS).and_then(map::table) {
                learned |= known.learn(rooms);
            }
            self.devices.insert(known.listed.serial.clone(), known);
        }
        if self.offer(&mut out) | learned {
            out.push(Output::Save);
            self.show(&mut out);
        }
        out.extend(told);
        self.advance(now_ms, &mut out);
        out
    }

    fn failed(&mut self, reason: &str, now_ms: u64, out: &mut Vec<Output>) {
        if self.trouble.as_deref() != Some(reason) {
            out.push(Output::Warning(reason.to_owned()));
            self.trouble = Some(reason.to_owned());
        }
        self.renewed = false;
        self.list_ms = now_ms.saturating_add(self.retry_ms);
        self.retry_ms = (self.retry_ms * 2).min(LONGEST_RETRY_MS);
    }

    /// Donne la liste à la maison si elle a changé.
    fn offer(&mut self, out: &mut Vec<Output>) -> bool {
        let devices: Vec<_> = self.devices.values().filter_map(|known| known.listed.device()).collect();
        let changed = self.offered.as_ref() != Some(&devices);
        if changed {
            self.offered = Some(devices.clone());
            out.push(Output::Devices(devices));
        }
        changed
    }

    /// La liaison, si elle a changé depuis la dernière fois.
    pub fn link(&mut self) -> Option<Link> {
        let missing = self.devices.values().find_map(Known::missing);
        let (state, trouble) = if self.expired {
            ("Le compte est à relier de nouveau", true)
        } else if let Some(trouble) = self.trouble.as_deref().or(self.broker) {
            (trouble, true)
        } else if self.client.is_none() {
            ("Connexion en cours", false)
        } else if self.devices.is_empty() && !self.listing {
            ("Aucun aspirateur dans ce compte", true)
        } else if let Some(missing) = &missing {
            (missing.as_str(), true)
        } else {
            ("Relié", false)
        };
        let rooms = self.devices.values().filter_map(|known| known.rooms.as_ref());
        let link = Link {
            state: state.into(),
            trouble,
            devices: self.devices.len(),
            rooms: rooms.map(|rooms| rooms.all.len()).sum(),
            map: self.devices.values().any(|known| known.outline.is_some()),
        };
        let changed = self.linked.as_ref() != Some(&link);
        changed.then(|| self.linked.insert(link).clone())
    }
}

/// Le numéro d'une commande, différent même après un redémarrage.
fn signature(sequence: u32, now_ms: u64) -> u32 {
    u32::try_from(now_ms / 1000 % 1_000_000_000).unwrap_or_default().wrapping_add(sequence)
}

/// Un message pour un aspirateur : `protocol` vaut 2 pour commander, 3 pour tout lire.
fn message(
    known: &Known,
    client: &str,
    account: &Account,
    protocol: u8,
    data: &Value,
    sequence: u32,
    now_ms: u64,
) -> Output {
    // Le contenu est un texte dans le message, et non un objet.
    let payload = json!({
        "account_id": account.user(), "data": data, "device_sn": known.listed.serial,
        "protocol": protocol, "t": now_ms,
    });
    let whole = json!({
        "head": {
            "client_id": client, "cmd": 65537, "cmd_status": 2, "msg_seq": sequence, "seed": "",
            "sess_id": client, "sign_code": 0, "timestamp": now_ms, "version": "1.0.0.1",
        },
        "payload": payload.to_string(),
    });
    Output::Publish(known.topic("req"), whole.to_string().into_bytes())
}

/// Cherche les valeurs dans un message, emballé une ou deux fois, parfois en texte.
fn points(whole: Value, depth: u8) -> Option<Points> {
    let Value::Object(mut whole) = whole else { return None };
    match whole.remove("data") {
        Some(Value::Object(points)) => return Some(points),
        // Un message sans valeur est quand même une réponse.
        Some(_) => return Some(Points::new()),
        None => {}
    }
    match whole.remove("payload").filter(|_| depth < 3)? {
        Value::String(text) => points(serde_json::from_str(&text).ok()?, depth + 1),
        inner => points(inner, depth + 1),
    }
}

#[cfg(test)]
mod tests {
    use genkano_model::VacuumOrder;

    use super::*;
    use crate::account::tests::{account, reply};
    use crate::robot::tests::status;

    const TOPIC: &str = "cmd/eufy_home/T2351/AAA/res";

    fn id() -> DeviceId {
        DeviceId::new("AAA").unwrap()
    }

    fn listed() -> Value {
        json!({"code": 0, "data": {"devices": [
            {"device": {"device_sn": "AAA", "device_model": "T2351", "alias_name": "Robert", "dps": {"163": "40"}}},
        ]}})
    }

    /// Ce que le courtier apporte, emballé comme le fait l'aspirateur.
    fn told(points: &Value) -> Vec<u8> {
        let inner = json!({"head": {}, "payload": {"protocol": 2, "data": points}});
        json!({"head": {}, "payload": inner.to_string()}).to_string().into_bytes()
    }

    fn ready() -> Controller {
        let mut controller = Controller::new(account(), &[]);
        controller.start(0);
        controller.answered(Call::List, reply(&listed()), 0);
        controller.connected("nom".into(), 0);
        controller.message(TOPIC, &told(&json!({"153": status(3, None)})), 1);
        controller
    }

    fn sent(out: &[Output]) -> Value {
        let publish = out.iter().find_map(|output| match output {
            Output::Publish(topic, payload) if topic == "cmd/eufy_home/T2351/AAA/req" => Some(payload),
            _ => None,
        });
        let whole: Value = serde_json::from_slice(publish.unwrap()).unwrap();
        serde_json::from_str(whole["payload"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn a_robot_is_found_followed_and_asked() {
        let mut controller = Controller::new(account(), &[]);
        let out = controller.start(0);
        assert!(
            matches!(&out[..], [Output::Devices(none), Output::Fetch(Call::List, _)] if none.is_empty()),
            "{out:?}"
        );
        let out = controller.answered(Call::List, reply(&listed()), 0);
        assert!(
            matches!(&out[..], [Output::Devices(one), Output::Save, Output::State(_, State::Battery(_))] if one.len() == 1),
            "{out:?}"
        );

        let out = controller.connected("nom".into(), 10);
        assert_eq!(out[0], Output::Subscribe(TOPIC.into()));
        assert_eq!((&sent(&out)["protocol"], &sent(&out)["account_id"]), (&3.into(), &"moi".into()));
        let out = controller.message(TOPIC, &told(&json!({"153": status(3, None), "163": "40"})), 20);
        assert_eq!(out, [Output::Available(id(), true), Output::State(id(), State::Vacuum(Vacuum::Docked))]);
        assert_eq!(controller.link().unwrap().state, "Relié");
        assert_eq!(controller.link(), None);

        // Il reste connu sans Internet.
        let mut again = Controller::new(account(), &controller.saved());
        assert!(matches!(&again.start(0)[0], Output::Devices(one) if one[0].name == "Robert"));
    }

    #[test]
    fn chosen_rooms_are_cleaned_once() {
        let mut controller = ready();
        let out = controller.message(TOPIC, &told(&json!({"165": map::tests::given()})), 2);
        let kitchen = Room { id: 3, name: "Cuisine".into() };
        let bedroom = Room { id: 5, name: "Chambre 2".into() };
        assert_eq!(
            out[..2],
            [
                Output::Save,
                Output::Panels(vec![Panel {
                    device: id(),
                    rooms: vec![kitchen, bedroom],
                    clean_water: false,
                    dirty_water: false
                }])
            ]
        );
        assert_eq!(out[4], Output::Here(id(), None));
        assert_eq!(controller.link().unwrap().rooms, 2);

        assert!(matches!(&controller.adjust(1, &id(), Touch::Clean, 2)[..], [Output::Adjusted(1, Err(_))]));
        let out = controller.adjust(2, &id(), Touch::Room(5, true), 2);
        assert_eq!(out, [Output::Adjusted(2, Ok(())), Output::Chosen(id(), 5, true)]);
        assert!(matches!(&controller.adjust(3, &id(), Touch::Room(9, true), 2)[..], [Output::Adjusted(3, Err(_))]));
        let asked = sent(&controller.adjust(4, &id(), Touch::Clean, 1000));
        assert_eq!(asked["data"]["152"], map::order(8, &[5], controller.devices["AAA"].starting.unwrap().0));
        let out = controller.message(TOPIC, &told(&json!({"153": status(5, Some((6, 0)))})), 2000);
        let clean = Output::State(id(), State::Vacuum(Vacuum::Cleaning));
        assert_eq!(out, [clean, Output::Adjusted(4, Ok(())), Output::Chosen(id(), 5, false)]);
        assert!(matches!(&controller.adjust(5, &id(), Touch::Clean, 2000)[..], [Output::Adjusted(5, Err(_))]));

        // Les pièces survivent à un redémarrage.
        let mut again = Controller::new(account(), &controller.saved());
        assert!(again.start(0).iter().any(|output| matches!(output, Output::Panels(all) if all[0].rooms.len() == 2)));
    }

    #[test]
    fn the_water_of_the_station_is_shown() {
        let mut controller = ready();
        let level = |base64: &str| told(&json!({"173": base64}));
        // 76 %, puis 75 %, puis un message qui n'en parle pas.
        let out = controller.message(TOPIC, &level("BCoCCEw="), 2);
        let water = |clean: &str| Output::Water(id(), Water { clean: Some(clean.into()), dirty: None });
        assert!(matches!(&out[0], Output::Panels(all) if all[0].clean_water && !all[0].dirty_water), "{out:?}");
        assert_eq!(out[1..], [water("76 %")]);
        assert_eq!(controller.message(TOPIC, &level("BCoCCEs="), 3), [water("75 %")]);
        assert!(controller.message(TOPIC, &level("BBICCAE="), 4).is_empty());
    }

    #[test]
    fn a_silent_start_fails() {
        let mut controller = ready();
        controller.message(TOPIC, &told(&json!({"165": map::tests::given()})), 2);
        controller.adjust(1, &id(), Touch::Room(3, true), 2);
        controller.adjust(2, &id(), Touch::Clean, 2);
        assert_eq!(controller.wake_ms(), Some(2 + START_MS));
        assert!(matches!(&controller.timer(2 + START_MS)[..], [Output::Adjusted(2, Err(_))]));
        controller.adjust(3, &id(), Touch::Clean, 2);
        let out = controller.disconnected("coupé");
        assert!(out.iter().any(|output| matches!(output, Output::Adjusted(3, Err(_)))), "{out:?}");
    }

    #[test]
    fn a_robot_is_followed_from_room_to_room() {
        const MAP: &str = "biz/eufy_home/T2351/AAA/res";
        let mut controller = ready();
        controller.message(TOPIC, &told(&json!({"165": map::tests::given()})), 2);
        assert!(controller.message(MAP, &map::tests::at(-100, -50), 3).is_empty());
        let here = |name: &str| [Output::Here(id(), Some(name.into()))];
        assert_eq!(controller.message(MAP, &map::tests::plan(), 3), here("Cuisine"));
        assert!(controller.message(MAP, &map::tests::at(-60, -50), 3).is_empty());
        assert_eq!(controller.message(MAP, &map::tests::at(-90, 10), 3), here("Chambre 2"));
        assert!(controller.message(MAP, b"abc", 3).is_empty());
        assert!(controller.link().unwrap().map);
    }

    #[test]
    fn a_broker_that_refuses_the_map_is_joined_without_it() {
        let mut controller = ready();
        let follows = |out: Vec<Output>| out.iter().filter(|one| matches!(one, Output::Subscribe(_))).count();
        controller.disconnected("coupé");
        assert_eq!(follows(controller.connected("nom".into(), 5)), 2);
        controller.disconnected("coupé");
        assert_eq!(follows(controller.connected("nom".into(), 6)), 1);
    }

    #[test]
    fn an_order_starts_then_resumes() {
        let mut controller = ready();
        let clean = Command::SetVacuum(VacuumOrder::Clean);
        let out = controller.command(1, &id(), clean, 1000);
        assert_eq!(out[0], Output::Sent(1, State::Vacuum(Vacuum::Cleaning)));
        let first = sent(&out);
        assert_eq!(
            (&first["protocol"], &first["data"]["152"]),
            (&2.into(), &order(VacuumOrder::Clean, false, 5).into())
        );
        controller.message(TOPIC, &told(&json!({"153": status(5, Some((6, 0)))})), 2000);
        let out = controller.message(TOPIC, &told(&json!({"153": status(0, None)})), 3000);
        assert_eq!(out, [Output::State(id(), State::Vacuum(Vacuum::Paused))]);
        let again = sent(&controller.command(2, &id(), clean, 1000));
        assert_eq!(again["data"]["152"], order(VacuumOrder::Clean, true, 6));
    }

    #[test]
    fn an_order_already_done_is_confirmed_at_once() {
        let mut controller = ready();
        let out = controller.command(1, &id(), Command::SetVacuum(VacuumOrder::Dock), 1000);
        let docked = State::Vacuum(Vacuum::Docked);
        assert_eq!(out, [Output::Sent(1, docked), Output::State(id(), docked)]);
        let out = controller.command(2, &id(), Command::SetVacuum(VacuumOrder::Pause), 1000);
        assert!(matches!(&out[..], [Output::Failed(2, _)]));
    }

    #[test]
    fn a_silent_robot_or_broker_refuses_orders() {
        let mut controller = ready();
        let clean = Command::SetVacuum(VacuumOrder::Clean);
        let mut out = Vec::new();
        for _ in 0..=SILENCES {
            let now_ms = controller.wake_ms().unwrap();
            out = controller.timer(now_ms);
        }
        assert_eq!(out[0], Output::Available(id(), false));
        assert_eq!(controller.command(1, &id(), clean, 0), [Output::Failed(1, SILENT.into())]);
        // Un seul message suffit à le retrouver.
        assert_eq!(controller.message(TOPIC, &told(&json!({})), 0), [Output::Available(id(), true)]);

        let lost = [Output::Warning("coupé".into()), Output::Available(id(), false)];
        assert_eq!(controller.disconnected("coupé"), lost);
        assert!(controller.disconnected("coupé").is_empty());
        assert_eq!(controller.link().unwrap().state, "coupé");
        assert_eq!(controller.command(2, &id(), clean, 0), [Output::Failed(2, OFFLINE.into())]);
        let other = DeviceId::new("BBB").unwrap();
        assert_eq!(controller.command(3, &other, clean, 0), [Output::Failed(3, GONE.into())]);
    }

    #[test]
    fn an_old_token_is_renewed_once() {
        let mut controller = ready();
        let old = || Ok(Reply { status: 401, body: br#"{"code":401,"msg":"token error"}"#.into() });
        assert_eq!(controller.answered(Call::List, old(), 0), [Output::Renew]);
        assert!(matches!(&controller.renewed(account(), 5)[..], [Output::Fetch(Call::List, _)]));
        assert!(matches!(&controller.answered(Call::List, old(), 5)[..], [Output::Warning(_)]));
        assert_eq!(controller.link().map(|link| link.trouble), Some(true));

        // Refusé : rien n'est plus demandé, mais l'aspirateur reste joint.
        controller.stale(true, 10);
        assert_eq!(controller.link().unwrap().state, "Le compte est à relier de nouveau");
        let out = controller.command(1, &id(), Command::SetVacuum(VacuumOrder::Clean), 20);
        assert!(matches!(&out[..], [Output::Sent(..), Output::Publish(..)]));
    }

    #[test]
    fn the_link_says_why_a_state_is_missing() {
        let mut controller = Controller::new(account(), &[]);
        controller.start(0);
        controller.disconnected("fermé");
        let out = controller.answered(Call::List, reply(&listed()), 0);
        assert!(out.contains(&Output::Available(id(), false)), "{out:?}");
        controller.connected("nom".into(), 0);
        let state = |controller: &mut Controller| controller.link().unwrap().state;
        assert!(state(&mut controller).contains("pas encore répondu"));
        controller.message(TOPIC, &told(&json!({"163": "40", "167": "x"})), 1);
        assert_eq!(state(&mut controller), "L'aspirateur répond sans son état. Valeurs : 163, 167");
        let wrong = told(&json!({"153": "?"}));
        assert!(matches!(&controller.message(TOPIC, &wrong, 1)[..], [Output::Warning(_)]));
        assert!(controller.message(TOPIC, &wrong, 1).is_empty());
        assert!(state(&mut controller).contains("ne se lit pas"));
        controller.message(TOPIC, &told(&json!({"153": status(3, None)})), 1);
        assert_eq!(state(&mut controller), "Relié");
    }

    #[test]
    fn a_refused_order_fails() {
        let mut controller = ready();
        controller.command(7, &id(), Command::SetVacuum(VacuumOrder::Clean), 1000);
        // Refus de la première commande : méthode 0, numéro 5, résultat 1.
        let refused = json!({"152": "BBAFGAE="});
        assert_eq!(
            controller.message(TOPIC, &told(&refused), 0),
            [Output::Failed(7, "l'aspirateur refuse la commande".into())]
        );
        assert!(controller.message(TOPIC, &told(&refused), 0).is_empty());
        assert!(matches!(&controller.message(TOPIC, b"abc", 0)[..], [Output::Warning(_)]));
        assert!(controller.message("cmd/eufy_home/T2351/BBB/res", b"abc", 0).is_empty());
    }
}
