use std::collections::{BTreeMap, BTreeSet, VecDeque};

use genkano_model::{Capability, Celsius, Command, Device, DeviceId, Percent, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::device::{self, Kind, Listed, STEP, Values, offered};
use crate::hub::{self, Heard, Target};
use crate::{API, PLATFORM, twin};

/// Entre deux questions sur toutes les valeurs. Le service bloque les comptes trop
/// bavards : jamais moins de 30 secondes sans raison.
const POLL_MS: u64 = 60_000;
/// Après une commande, le temps que l'appareil la suive, puis une dernière fois.
const SOON_MS: u64 = 4_000;
const LATER_MS: u64 = 11_000;
/// Une valeur d'avant la commande ne la contredit pas pendant ce temps.
const HOLD_MS: u64 = 10_000;
/// Le service ferme une connexion muette après 30 secondes, et parle toutes les 15.
const PING_MS: u64 = 15_000;
const SILENCE_MS: u64 = 50_000;
/// Le temps laissé au service pour donner la liste des appareils.
const LIST_MS: u64 = 10_000;
const FIRST_RETRY_MS: u64 = 15_000;
const LONGEST_RETRY_MS: u64 = 15 * 60_000;
/// Questions sans réponse avant de dire que les appareils ne répondent plus.
const FAILURES: u32 = 3;
/// Commandes envoyées à la fois. L'hôte en permet quatre, et une question en a besoin.
const AT_ONCE: usize = 3;
const MAX_DEVICES: usize = 300;

/// La clé publique de l'application Hilo, la même pour tout le monde.
const KEY: (&str, &str) = ("Ocp-Apim-Subscription-Key", "20eeaedcb86945afa3fe792cea89b8bf");
const JSON: (&str, &str) = ("Content-Type", "application/json; charset=utf-8");

const REPLACED: &str = "une commande plus récente l'a remplacée";
const UNREACHABLE: &str = "Hilo ne répond pas";

/// Ce qu'une demande au service attend en retour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// Les logements du compte.
    Locations,
    /// L'adresse de la connexion.
    Negotiate,
    /// Le numéro de la connexion.
    Greet,
    /// Toutes les valeurs.
    Values,
    /// Une commande de la maison.
    Order(u64),
}

/// Le genre d'une demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Lire.
    Get,
    /// Demander.
    Post,
    /// Changer.
    Put,
}

/// Une demande au service. L'hôte y ajoute le jeton du compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Son genre.
    pub method: Method,
    /// L'adresse complète.
    pub url: String,
    /// Les en-têtes.
    pub headers: Vec<(String, String)>,
    /// Le contenu, en JSON.
    pub body: Vec<u8>,
}

/// Une réponse du service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// Son statut.
    pub status: u16,
    /// Son contenu.
    pub body: Vec<u8>,
}

/// Aucune réponse n'est arrivée, et pourquoi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// Le serveur est introuvable, ou le compte n'a pas donné son jeton.
    Unreachable,
    /// La réponse a pris trop de temps.
    TooSlow,
    /// La réponse est trop longue.
    TooBig,
    /// Genkano n'a pas laissé partir la demande.
    Forbidden,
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
    /// Envoie une demande.
    Fetch(Call, Request),
    /// Ouvre la connexion, avec ces en-têtes. Il n'y en a qu'une à la fois.
    Connect(String, Vec<(String, String)>),
    /// Envoie un message sur la connexion.
    Say(String),
    /// Ferme la connexion.
    Hang,
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande n'est pas partie, ou le service l'a refusée.
    Failed(u64, String),
    /// Ce que rend [`Controller::saved`] a changé.
    Save,
    /// À écrire dans le journal.
    Warning(String),
}

/// La liaison avec le service, en mots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Ce qu'elle fait, ou ce qui l'empêche.
    pub state: String,
    /// Quelque chose l'empêche.
    pub trouble: bool,
    /// Combien d'appareils la maison reçoit.
    pub devices: usize,
}

/// Le logement suivi : le premier du compte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Location {
    id: u64,
    hilo_id: String,
}

/// Ce qui survit à un redémarrage : les appareils restent connus sans Internet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    location: Option<Location>,
    devices: Vec<Listed>,
}

struct Known {
    listed: Listed,
    values: Values,
    /// Ce qu'il a déjà montré : une capacité ne disparaît pas.
    shown: BTreeSet<Capability>,
    told: BTreeMap<Capability, State>,
    available: Option<bool>,
}

/// La valeur qu'une commande attend, et jusqu'à quand une autre est ignorée.
#[derive(Debug, Clone, Copy)]
struct Expected {
    state: State,
    until_ms: u64,
}

struct Order {
    order: u64,
    device: u64,
    command: Command,
    /// Trop vieille, elle surprendrait la personne.
    until_ms: u64,
}

/// Où en est la connexion ouverte.
#[derive(Debug, Default)]
enum Hub {
    #[default]
    Closed,
    Negotiating,
    /// Le service de connexions prépare la sienne.
    Greeting {
        url: String,
        token: String,
    },
    Opening,
    Shaking,
    /// Abonnée. `number` dit que le logement a déjà été donné comme un nombre.
    Waiting {
        since_ms: u64,
        number: bool,
    },
    Live,
}

/// L'attente entre deux essais, plus longue après chaque échec.
#[derive(Debug, Clone, Copy)]
struct Retry {
    at_ms: u64,
    delay_ms: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Self { at_ms: 0, delay_ms: FIRST_RETRY_MS }
    }
}

impl Retry {
    fn later(&mut self, now_ms: u64) {
        self.at_ms = now_ms.saturating_add(self.delay_ms);
        self.delay_ms = (self.delay_ms * 2).min(LONGEST_RETRY_MS);
    }
}

/// Suit un compte Hilo.
#[derive(Default)]
pub struct Controller {
    /// Le compte est à relier de nouveau. L'hôte relance alors l'extension.
    expired: bool,
    location: Option<Location>,
    /// Le logement vient d'être redemandé : un autre compte a pu être relié.
    located: bool,
    devices: BTreeMap<u64, Known>,
    /// La dernière liste donnée à la maison.
    offered: Option<Vec<Device>>,
    asking_location: bool,
    location_retry: Retry,
    hub: Hub,
    hub_retry: Retry,
    heard_ms: u64,
    ping_ms: u64,
    polling: bool,
    poll_ms: u64,
    poll_delay_ms: u64,
    /// Une question de plus, à ce moment.
    again_ms: Option<u64>,
    /// Questions de suite sans réponse.
    failures: u32,
    /// Une première réponse, bonne ou non, est arrivée.
    answered: bool,
    expected: BTreeMap<(u64, Capability), Expected>,
    queue: VecDeque<Order>,
    flying: BTreeMap<u64, Order>,
    /// Ce qui empêche la connexion ouverte, puis les questions.
    hub_trouble: Option<String>,
    values_trouble: Option<String>,
    /// La dernière liaison montrée.
    linked: Option<Link>,
    /// Le dernier refus écrit dans le journal, pour ne pas le répéter.
    warned: Option<(Call, u16)>,
}

impl Controller {
    /// Reprend les appareils déjà connus.
    pub fn new(saved: &[u8]) -> Self {
        let Memory { location, devices } = serde_json::from_slice(saved).unwrap_or_default();
        let known = devices.into_iter().take(MAX_DEVICES).map(|listed| (listed.id, Known::new(listed))).collect();
        Self { location, devices: known, poll_delay_ms: POLL_MS, ..Self::default() }
    }

    /// Ce qui doit survivre à un redémarrage.
    pub fn saved(&self) -> Vec<u8> {
        let devices = self.devices.values().map(|known| known.listed.clone()).collect();
        serde_json::to_vec(&Memory { location: self.location.clone(), devices }).unwrap_or_default()
    }

    /// Commence à suivre le compte.
    pub fn start(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        if self.devices.is_empty() {
            self.offer(&mut out);
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// Le service ne veut plus du compte : ses appareils restent, sans réponse.
    pub fn expired(&mut self) -> Vec<Output> {
        let mut out = Vec::new();
        self.expired = true;
        let orders = std::mem::take(&mut self.queue).into_iter().map(|order| order.order);
        out.extend(orders.chain(std::mem::take(&mut self.flying).into_keys()).map(unlinked));
        self.offer(&mut out);
        self.lose_everyone(&mut out);
        out
    }

    /// La réponse à une demande.
    pub fn answered(&mut self, call: Call, reply: Result<Reply, Lost>, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let status = reply.as_ref().map_or(0, |reply| reply.status);
        let lost = reply.as_ref().err().copied();
        let good = reply.ok().filter(|reply| (200..300).contains(&reply.status)).map(|reply| reply.body);
        let trouble = good.is_none().then(|| {
            let step = self.step(call);
            match lost {
                None => format!("Hilo refuse une demande ({step}, statut {status})"),
                Some(Lost::Unreachable) => format!("{UNREACHABLE} ({step})"),
                Some(Lost::TooSlow) => format!("Hilo répond trop lentement ({step})"),
                Some(Lost::TooBig) => format!("Hilo répond trop longuement ({step})"),
                Some(Lost::Forbidden) => format!("Genkano refuse la demande ({step})"),
            }
        });
        if let Some(trouble) = trouble.as_ref().filter(|_| !matches!(call, Call::Order(_))) {
            if self.warned != Some((call, status)) {
                out.push(Output::Warning(trouble.clone()));
                self.warned = Some((call, status));
            }
        } else if good.is_some() && self.warned.is_some_and(|(warned, _)| warned == call) {
            self.warned = None;
        }
        match call {
            Call::Values => self.values_trouble = trouble,
            Call::Locations | Call::Negotiate | Call::Greet if trouble.is_some() => self.hub_trouble = trouble,
            _ => {}
        }
        match call {
            Call::Locations => self.located(good.as_deref(), now_ms, &mut out),
            Call::Negotiate => self.negotiated(good.as_deref(), now_ms, &mut out),
            Call::Greet => self.greeted(good.as_deref(), now_ms, &mut out),
            Call::Values => self.polled(good.as_deref(), now_ms, &mut out),
            Call::Order(order) => self.ordered(order, good.is_some(), status, now_ms, &mut out),
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// Ce que cherchait une demande. Le serveur des connexions est choisi par Hilo :
    /// son nom aide à comprendre un refus.
    fn step(&self, call: Call) -> String {
        match (call, &self.hub) {
            (Call::Locations, _) => "logement".into(),
            (Call::Negotiate, _) => "connexion".into(),
            (Call::Greet, Hub::Greeting { url, .. }) => {
                let host = url.split("://").nth(1).and_then(|rest| rest.split(['/', '?']).next()).unwrap_or_default();
                format!("serveur {}", host.chars().take(60).collect::<String>())
            }
            (Call::Greet, _) => "serveur".into(),
            (Call::Values, _) => "valeurs".into(),
            (Call::Order(_), _) => "commande".into(),
        }
    }

    /// La connexion est ouverte.
    pub fn opened(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        if matches!(self.hub, Hub::Opening) {
            self.hub = Hub::Shaking;
            self.heard_ms = now_ms;
            self.ping_ms = now_ms.saturating_add(PING_MS);
            out.push(Output::Say(hub::handshake()));
        }
        out
    }

    /// La connexion ne s'est pas ouverte, ou s'est coupée.
    pub fn closed(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        // Une coupure arrive de temps en temps. Sans liste, elle compte.
        if !matches!(self.hub, Hub::Live) {
            self.fail("Hilo a fermé la connexion avant de donner la liste", &mut out);
        }
        self.hub = Hub::Closed;
        self.hub_retry.later(now_ms);
        out
    }

    /// Un message de la connexion.
    pub fn received(&mut self, text: &str, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.heard_ms = now_ms;
        for heard in hub::read(text) {
            match heard {
                Heard::Welcome if matches!(self.hub, Hub::Shaking) => self.subscribe(false, now_ms, &mut out),
                Heard::Welcome => {}
                Heard::Refused => self.insist(now_ms, &mut out),
                Heard::Devices(all, others) => self.list(all, &others, now_ms, &mut out),
                Heard::Added(all) => {
                    let known: BTreeSet<_> = all.iter().map(|listed| listed.id).collect();
                    let others = self.devices.values().map(|known| known.listed.clone());
                    let others: Vec<_> = others.filter(|listed| !known.contains(&listed.id)).collect();
                    self.replace([others, all].concat(), &mut out);
                    self.poll_ms = self.poll_ms.min(now_ms.saturating_add(SOON_MS));
                }
                Heard::Values(all) => self.values(all, now_ms, &mut out),
                Heard::Closed => self.hang(now_ms, &mut out),
            }
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// Une commande de la maison.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        if self.expired {
            return vec![unlinked(order)];
        }
        let mut out = Vec::new();
        let id = device.as_str().parse().ok().filter(|id| self.devices.contains_key(id));
        let Some(device) = id else {
            return vec![Output::Failed(order, "cet appareil n'est plus dans le compte Hilo".into())];
        };
        // Un doigt qui glisse n'envoie que sa dernière valeur.
        let setting = command.target_state().capability();
        let same = |one: &Order| one.device == device && one.command.target_state().capability() == setting;
        if let Some(at) = self.queue.iter().position(same)
            && let Some(old) = self.queue.remove(at)
        {
            out.push(Output::Failed(old.order, REPLACED.into()));
        }
        self.queue.push_back(Order { order, device, command, until_ms: now_ms.saturating_add(HOLD_MS) });
        self.advance(now_ms, &mut out);
        out
    }

    /// Du temps a passé.
    pub fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.advance(now_ms, &mut out);
        out
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> Option<u64> {
        if self.expired {
            return None;
        }
        if !self.located {
            return (!self.asking_location).then_some(self.location_retry.at_ms);
        }
        let hub = match self.hub {
            Hub::Closed => Some(self.hub_retry.at_ms),
            // L'hôte répond toujours à une demande.
            Hub::Negotiating | Hub::Greeting { .. } | Hub::Opening => None,
            Hub::Waiting { since_ms, .. } => Some(self.ping_ms.min(since_ms.saturating_add(LIST_MS))),
            Hub::Shaking | Hub::Live => Some(self.ping_ms),
        };
        let poll = (!self.polling && !self.devices.is_empty())
            .then(|| self.again_ms.map_or(self.poll_ms, |again| again.min(self.poll_ms)));
        [hub, poll].into_iter().flatten().min()
    }

    /// Fait tout ce qui est dû.
    fn advance(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        while self.queue.front().is_some_and(|order| order.until_ms <= now_ms)
            && let Some(old) = self.queue.pop_front()
        {
            out.push(Output::Failed(old.order, UNREACHABLE.into()));
        }
        let Some(Location { id, hilo_id }) = self.location.clone().filter(|_| self.located) else {
            if !self.asking_location && now_ms >= self.location_retry.at_ms {
                self.asking_location = true;
                out.push(get(Call::Locations, format!("{API}/Automation/v1/api/Locations")));
            }
            return;
        };
        self.follow_hub(now_ms, out);
        let due = now_ms >= self.poll_ms || self.again_ms.is_some_and(|again| now_ms >= again);
        if due && !self.polling && !self.devices.is_empty() {
            self.polling = true;
            self.again_ms = None;
            let (url, body) = (format!("{PLATFORM}/api/digital-twin/v3/graphql"), twin::question(&hilo_id));
            let headers = headers(&[JSON]);
            out.push(Output::Fetch(Call::Values, Request { method: Method::Post, url, headers, body }));
        }
        while self.flying.len() < AT_ONCE
            && let Some(order) = self.queue.pop_front()
        {
            self.fly(order, id, now_ms, out);
        }
    }

    fn follow_hub(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        match self.hub {
            Hub::Closed if now_ms >= self.hub_retry.at_ms => {
                self.hub = Hub::Negotiating;
                let (url, body) = (format!("{API}/DeviceHub/negotiate"), b"{}".to_vec());
                let headers = headers(&[KEY, JSON]);
                out.push(Output::Fetch(Call::Negotiate, Request { method: Method::Post, url, headers, body }));
            }
            Hub::Closed | Hub::Negotiating | Hub::Greeting { .. } | Hub::Opening => {}
            Hub::Shaking | Hub::Waiting { .. } | Hub::Live => {
                if now_ms >= self.heard_ms.saturating_add(SILENCE_MS) {
                    return self.hang(now_ms, out);
                }
                if now_ms >= self.ping_ms {
                    self.ping_ms = now_ms.saturating_add(PING_MS);
                    out.push(Output::Say(hub::ping()));
                }
                if let Hub::Waiting { since_ms, .. } = self.hub
                    && now_ms >= since_ms.saturating_add(LIST_MS)
                {
                    self.insist(now_ms, out);
                }
            }
        }
    }

    fn located(&mut self, body: Option<&[u8]>, now_ms: u64, out: &mut Vec<Output>) {
        self.asking_location = false;
        let all: Value = body.and_then(|body| serde_json::from_slice(body).ok()).unwrap_or_default();
        let all = all.as_array().map(Vec::as_slice).unwrap_or_default();
        let read = |raw: &Value| {
            Some(Location { id: raw["id"].as_u64()?, hilo_id: raw["locationHiloId"].as_str()?.to_owned() })
        };
        let Some(location) = all.iter().find_map(read) else {
            if body.is_some() {
                self.fail("ce compte Hilo n'a pas de logement", out);
            }
            self.location_retry.later(now_ms);
            // Les appareils connus se montrent quand même, sans réponse.
            self.answered = true;
            self.offer(out);
            return self.lose_everyone(out);
        };
        if all.len() > 1 {
            out.push(Output::Warning("ce compte Hilo a plusieurs logements, seul le premier est suivi".into()));
        }
        self.located = true;
        if self.location.as_ref() == Some(&location) {
            return;
        }
        self.location = Some(location);
        self.devices.clear();
        out.push(Output::Save);
        if self.answered {
            self.offer(out);
        }
    }

    fn negotiated(&mut self, body: Option<&[u8]>, now_ms: u64, out: &mut Vec<Output>) {
        let answer: Value = body.and_then(|body| serde_json::from_slice(body).ok()).unwrap_or_default();
        let text = |name: &str| answer[name].as_str().map(str::to_owned);
        let found = text("url").zip(text("accessToken"));
        let Some((next, (url, token))) = found.and_then(|found| Some((hub::negotiation(&found.0)?, found))) else {
            if body.is_some() {
                self.fail("Hilo n'a pas donné l'adresse de la connexion", out);
            }
            self.hub = Hub::Closed;
            return self.hub_retry.later(now_ms);
        };
        let headers = vec![("Authorization".into(), format!("Bearer {token}"))];
        self.hub = Hub::Greeting { url, token };
        out.push(Output::Fetch(Call::Greet, Request { method: Method::Post, url: next, headers, body: Vec::new() }));
    }

    fn greeted(&mut self, body: Option<&[u8]>, now_ms: u64, out: &mut Vec<Output>) {
        let Hub::Greeting { url, token } = std::mem::replace(&mut self.hub, Hub::Closed) else { return };
        let answer: Value = body.and_then(|body| serde_json::from_slice(body).ok()).unwrap_or_default();
        // Un ancien service ne donne que le second.
        let Some(id) = answer["connectionToken"].as_str().or(answer["connectionId"].as_str()) else {
            if body.is_some() {
                self.fail("Hilo n'a pas donné le numéro de la connexion", out);
            }
            return self.hub_retry.later(now_ms);
        };
        self.hub = Hub::Opening;
        let headers = vec![("Authorization".into(), format!("Bearer {token}"))];
        out.push(Output::Connect(hub::connection(&url, id), headers));
    }

    fn subscribe(&mut self, number: bool, now_ms: u64, out: &mut Vec<Output>) {
        let Some(location) = &self.location else { return };
        // L'application donne un texte. Un nombre a aussi fonctionné.
        let id = if number { json!(location.id) } else { json!(location.id.to_string()) };
        out.push(Output::Say(hub::subscribe(id)));
        self.hub = Hub::Waiting { since_ms: now_ms, number };
    }

    /// La liste ne vient pas : essaie l'autre écriture, puis une autre connexion.
    fn insist(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        match self.hub {
            Hub::Waiting { number: false, .. } => self.subscribe(true, now_ms, out),
            Hub::Waiting { number: true, .. } => {
                self.fail("Hilo n'a pas donné la liste des appareils", out);
                self.hang(now_ms, out);
            }
            _ => {}
        }
    }

    fn hang(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if matches!(self.hub, Hub::Shaking | Hub::Waiting { .. } | Hub::Live) {
            if !matches!(self.hub, Hub::Live) && self.hub_trouble.is_none() {
                self.fail("Hilo n'a pas répondu sur la connexion ouverte", out);
            }
            self.hub = Hub::Closed;
            self.hub_retry.later(now_ms);
            out.push(Output::Hang);
        }
    }

    /// La liste complète des appareils.
    fn list(&mut self, all: Vec<Listed>, others: &BTreeSet<String>, now_ms: u64, out: &mut Vec<Output>) {
        self.hub = Hub::Live;
        self.hub_trouble = None;
        if all.is_empty() {
            let others: Vec<_> = others.iter().map(String::as_str).collect();
            let text = format!("Hilo ne donne aucun appareil connu ({})", others.join(", "));
            self.fail(&text, out);
        }
        self.hub_retry = Retry::default();
        // Une panne du service ne vide pas la maison.
        if all.is_empty() && !self.devices.is_empty() {
            return;
        }
        let first = self.devices.is_empty();
        self.replace(all, out);
        if first {
            self.poll_ms = now_ms;
        }
    }

    fn replace(&mut self, all: Vec<Listed>, out: &mut Vec<Output>) {
        let before: Vec<_> = self.devices.values().map(|known| known.listed.clone()).collect();
        let mut old = std::mem::take(&mut self.devices);
        for listed in all.into_iter().take(MAX_DEVICES) {
            let known = match old.remove(&listed.id) {
                Some(known) => Known { listed, ..known },
                None => Known::new(listed),
            };
            self.devices.insert(known.listed.id, known);
        }
        if !before.iter().eq(self.devices.values().map(|known| &known.listed)) {
            out.push(Output::Save);
        }
        if self.answered {
            self.offer(out);
        }
    }

    fn values(&mut self, all: Vec<(Target, Values)>, now_ms: u64, out: &mut Vec<Output>) {
        let mut touched: BTreeMap<u64, Values> = BTreeMap::new();
        for (target, values) in all {
            let id = match target {
                Target::Id(id) => self.devices.contains_key(&id).then_some(id),
                Target::HiloId(name) => self.named(&name),
            };
            if let Some(id) = id {
                touched.entry(id).or_default().merge(values);
            }
        }
        self.absorb(touched, now_ms, out);
    }

    fn named(&self, hilo_id: &str) -> Option<u64> {
        self.devices.values().find(|known| known.listed.hilo_id == hilo_id).map(|known| known.listed.id)
    }

    fn polled(&mut self, body: Option<&[u8]>, now_ms: u64, out: &mut Vec<Output>) {
        self.polling = false;
        // Au départ, rien ne dit que les appareils sont là.
        let first = !std::mem::replace(&mut self.answered, true);
        let Some(all) = body.and_then(twin::read) else {
            if body.is_some() && self.failures == 0 {
                out.push(Output::Warning("Hilo n'a pas donné les valeurs des appareils".into()));
            }
            self.values_trouble.get_or_insert_with(|| "Hilo n'a pas donné les valeurs des appareils".into());
            self.failures += 1;
            self.poll_ms = now_ms.saturating_add(self.poll_delay_ms);
            self.poll_delay_ms = (self.poll_delay_ms * 2).min(LONGEST_RETRY_MS);
            self.offer(out);
            // La connexion ouverte donne aussi des valeurs : elle suffit à les garder.
            if matches!(self.hub, Hub::Live) {
                self.find_everyone(out);
            } else if self.failures >= FAILURES || first {
                self.lose_everyone(out);
            }
            return;
        };
        self.failures = 0;
        self.poll_delay_ms = POLL_MS;
        self.poll_ms = now_ms.saturating_add(POLL_MS);
        let found = all.into_iter().filter_map(|(name, values)| Some((self.named(&name)?, values))).collect();
        self.absorb(found, now_ms, out);
        // Un appareil que cette partie du service ne connaît pas revient aussi.
        self.find_everyone(out);
        // Une commande pas encore suivie mérite une autre question.
        self.expected.retain(|_, expected| expected.until_ms > now_ms);
        if let Some(until) = self.expected.values().map(|expected| expected.until_ms).max() {
            self.again_ms = Some(until.saturating_add(LATER_MS - HOLD_MS));
        }
    }

    /// Retient des valeurs, puis annonce ce que la maison doit savoir.
    fn absorb(&mut self, all: BTreeMap<u64, Values>, now_ms: u64, out: &mut Vec<Output>) {
        for (id, values) in &all {
            if let Some(known) = self.devices.get_mut(id) {
                known.values.merge(values.clone());
                known.shown.extend(known.values.states(known.listed.kind).into_iter().map(State::capability));
            }
        }
        if self.answered {
            self.offer(out);
        }
        for (id, new) in all {
            let Some(known) = self.devices.get_mut(&id) else { continue };
            let Some(device) = offered(&known.listed, &known.values, &known.shown) else { continue };
            if let Some(offline) = new.offline {
                known.available(!offline, &device.id, out);
            }
            let said: BTreeSet<_> = new.states(known.listed.kind).into_iter().map(State::capability).collect();
            for mut state in known.values.states(known.listed.kind) {
                let capability = state.capability();
                if !device.capabilities.contains(&capability) {
                    continue;
                }
                let mut confirms = false;
                if let Some(expected) = self.expected.get(&(id, capability)) {
                    // La valeur d'avant n'est pas une confirmation : il faut l'avoir entendue.
                    confirms = said.contains(&capability) && near(expected.state, state);
                    if confirms {
                        state = expected.state;
                    } else if now_ms < expected.until_ms {
                        continue;
                    }
                }
                if confirms {
                    self.expected.remove(&(id, capability));
                }
                if known.told.insert(capability, state) != Some(state) || confirms {
                    out.push(Output::State(device.id.clone(), state));
                }
            }
        }
    }

    /// Donne la liste à la maison, si elle a changé.
    fn offer(&mut self, out: &mut Vec<Output>) {
        let all = self.devices.values().filter_map(|known| offered(&known.listed, &known.values, &known.shown));
        let all: Vec<_> = all.collect();
        if self.offered.as_ref() != Some(&all) {
            out.push(Output::Devices(all.clone()));
            self.offered = Some(all);
        }
    }

    /// La connexion n'aboutit pas : l'écran et le journal disent pourquoi.
    fn fail(&mut self, trouble: &str, out: &mut Vec<Output>) {
        if self.hub_trouble.as_deref() != Some(trouble) {
            out.push(Output::Warning(trouble.into()));
            self.hub_trouble = Some(trouble.into());
        }
    }

    /// Où en est la liaison, à montrer à la personne. Rend `None` si rien n'a changé.
    pub fn link(&mut self) -> Option<Link> {
        let trouble = self.hub_trouble.as_ref().or(self.values_trouble.as_ref());
        let state = match (&self.hub, trouble) {
            _ if self.expired => "Compte à relier de nouveau",
            (_, Some(trouble)) => trouble,
            (Hub::Live, None) => "Connectée",
            (Hub::Waiting { .. }, None) => "Attend la liste des appareils",
            _ => "Se connecte",
        };
        let trouble = self.expired || trouble.is_some();
        let devices = self.offered.as_ref().map_or(0, Vec::len);
        let link = Link { state: state.into(), trouble, devices };
        (self.linked.as_ref() != Some(&link)).then(|| self.linked.insert(link).clone())
    }

    fn lose_everyone(&mut self, out: &mut Vec<Output>) {
        for known in self.devices.values_mut() {
            if let Some(device) = offered(&known.listed, &known.values, &known.shown) {
                known.available(false, &device.id, out);
            }
        }
    }

    /// Le service répond : chacun est là, sauf ceux qu'il dit débranchés.
    fn find_everyone(&mut self, out: &mut Vec<Output>) {
        for known in self.devices.values_mut() {
            if let Some(device) = offered(&known.listed, &known.values, &known.shown) {
                let online = known.values.offline != Some(true);
                known.available(online, &device.id, out);
            }
        }
    }

    /// Envoie une commande.
    fn fly(&mut self, order: Order, location: u64, now_ms: u64, out: &mut Vec<Output>) {
        let Some(known) = self.devices.get(&order.device) else {
            return out.push(Output::Failed(order.order, "cet appareil n'est plus dans le compte Hilo".into()));
        };
        let (body, command) = match written(order.command, known) {
            Ok(written) => written,
            Err(reason) => return out.push(Output::Failed(order.order, reason.into())),
        };
        let url = format!("{API}/Automation/v1/api/Locations/{location}/Devices/{}/Attributes", order.device);
        let (call, body) = (Call::Order(order.order), body.to_string().into_bytes());
        out.push(Output::Fetch(call, Request { method: Method::Put, url, headers: headers(&[KEY, JSON]), body }));
        // Une valeur reçue avant la réponse compte déjà.
        let state = command.target_state();
        let expected = Expected { state, until_ms: now_ms.saturating_add(2 * HOLD_MS) };
        self.expected.insert((order.device, state.capability()), expected);
        self.flying.insert(order.order, Order { command, ..order });
    }

    /// La réponse à une commande.
    fn ordered(&mut self, order: u64, good: bool, status: u16, now_ms: u64, out: &mut Vec<Output>) {
        let Some(Order { device, command, .. }) = self.flying.remove(&order) else { return };
        let state = command.target_state();
        let key = (device, state.capability());
        if !good {
            self.expected.remove(&key);
            return out.push(Output::Failed(
                order,
                match status {
                    0 => UNREACHABLE.into(),
                    _ => format!("Hilo a refusé la commande (statut {status})"),
                },
            ));
        }
        out.push(Output::Sent(order, state));
        self.again_ms = Some(now_ms.saturating_add(SOON_MS));
        let Some(known) = self.devices.get(&device) else { return };
        // L'appareil a répondu plus vite que le service.
        let early = !self.expected.contains_key(&key) && known.told.get(&key.1) == Some(&state);
        if early && let Ok(id) = DeviceId::new(device.to_string()) {
            out.push(Output::State(id, state));
        } else {
            self.expected.insert(key, Expected { state, until_ms: now_ms.saturating_add(HOLD_MS) });
        }
    }
}

impl Known {
    fn new(listed: Listed) -> Self {
        Self { listed, values: Values::default(), shown: BTreeSet::new(), told: BTreeMap::new(), available: None }
    }

    fn available(&mut self, online: bool, id: &DeviceId, out: &mut Vec<Output>) {
        if self.available.replace(online) != Some(online) {
            out.push(Output::Available(id.clone(), online));
        }
    }
}

/// L'appareil range une valeur dans ses propres crans.
fn near(expected: State, said: State) -> bool {
    match (expected, said) {
        (State::Brightness(expected), State::Brightness(said)) => expected.get().abs_diff(said.get()) <= 2,
        (State::ColorTemperature(expected), State::ColorTemperature(said)) => expected.get().abs_diff(said.get()) <= 5,
        (State::Color(expected), State::Color(said)) => expected.is_near(said),
        _ => expected == said,
    }
}

/// Une commande dans les mots de Hilo, et telle que l'appareil la suivra.
fn written(command: Command, Known { listed, values, .. }: &Known) -> Result<(Value, Command), &'static str> {
    let body = match command {
        Command::SetPower(on) => json!({"OnOff": on}),
        // Une lampe éteinte garderait sa nouvelle luminosité pour plus tard.
        Command::SetBrightness(level) if level > Percent::MIN && values.on != Some(true) => {
            json!({"OnOff": true, "Intensity": f64::from(level.get()) / 100.0})
        }
        Command::SetBrightness(level) => json!({"Intensity": f64::from(level.get()) / 100.0}),
        Command::SetColor(color) => json!({"Hue": color.hue.get(), "Saturation": color.saturation.get()}),
        Command::SetColorTemperature(mired) => json!({"ColorTemperature": device::kelvin(mired)}),
        Command::SetTargetTemperature(target) => {
            // Un demi-degré est le pas de Hilo.
            let half = (target.get() + STEP / 2).div_euclid(STEP) * STEP;
            let target = Celsius::new(half).map_err(|_| "cette consigne est hors des bornes")?;
            let degrees = f64::from(half) / 10.0;
            let body = if listed.kind == Kind::Central {
                if values.is_cooling() {
                    return Err("ce thermostat climatise en ce moment, sa consigne se règle dans l'application Hilo");
                }
                let mode = values.mode.as_ref().ok_or("ce thermostat n'a pas encore donné son mode")?;
                // Une consigne seule est refusée.
                let mut body = json!({"Thermostat24VMode": mode, "TargetTemperature": degrees});
                if let Some(cool) = values.cool {
                    body["CoolTemperatureSet"] = json!(cool);
                }
                body
            } else {
                json!({"TargetTemperature": degrees})
            };
            return Ok((body, Command::SetTargetTemperature(target)));
        }
        Command::SetCoverPosition(_)
        | Command::SetHeatingMode(_)
        | Command::SetLock(_)
        | Command::SetPlaying(_)
        | Command::SetVolume(_)
        | Command::SetVacuum(_) => return Err("Hilo ne sait pas faire cela"),
    };
    Ok((body, command))
}

fn unlinked(order: u64) -> Output {
    Output::Failed(order, "le compte Hilo est à relier de nouveau, dans l'écran Extensions".into())
}

fn headers(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
}

fn get(call: Call, url: String) -> Output {
    Output::Fetch(call, Request { method: Method::Get, url, headers: headers(&[KEY]), body: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: char = '\u{1e}';

    /// Un compte déjà prêt : la connexion est ouverte et les valeurs sont connues.
    struct House {
        controller: Controller,
        now_ms: u64,
    }

    fn reply(body: Value) -> Result<Reply, Lost> {
        Ok(Reply { status: 200, body: body.to_string().into_bytes() })
    }

    fn message(target: &str, argument: Value) -> String {
        format!("{}{END}", json!({"type": 1, "target": target, "arguments": [argument]}))
    }

    fn devices() -> Value {
        json!([
            {"id": 10, "hiloId": "h10", "name": "Salon", "type": "Thermostat", "supportedAttributesList": "Power"},
            {"id": 11, "hiloId": "h11", "name": "Lampe", "type": "LightDimmer",
                "supportedAttributesList": ["OnOff", "Intensity"]},
            {"id": 12, "hiloId": "h12", "name": "Plancher", "type": "Gateway"},
        ])
    }

    fn values(target: f64, on: &str) -> Value {
        json!({"data": {"getLocation": {"devices": [
            {"hiloId": "h10", "connectionStatus": "CONNECTED", "ambientTemperature": {"value": 20.5},
                "ambientTempSetpoint": {"value": target}, "ambientHumidity": 0,
                "power": {"value": 1.5, "kind": "KILOWATT"}},
            {"hiloId": "h11", "connectionStatus": "CONNECTED", "state": on, "level": 40},
        ]}}})
    }

    fn id(text: &str) -> DeviceId {
        DeviceId::new(text).unwrap()
    }

    fn calls(out: &[Output]) -> Vec<Call> {
        out.iter().filter_map(|one| if let Output::Fetch(call, _) = one { Some(*call) } else { None }).collect()
    }

    fn states(out: &[Output], device: &str) -> Vec<State> {
        let own = |one: &Output| match one {
            Output::State(known, state) if known.as_str() == device => Some(*state),
            _ => None,
        };
        out.iter().filter_map(own).collect()
    }

    /// Le contenu de la commande envoyée.
    fn sent(out: &[Output]) -> (String, Value) {
        let found = out.iter().find_map(|one| match one {
            Output::Fetch(Call::Order(_), request) => Some(request),
            _ => None,
        });
        let request = found.unwrap();
        (request.url.clone(), serde_json::from_slice(&request.body).unwrap())
    }

    impl House {
        fn open() -> (Self, Vec<Output>) {
            let mut controller = Controller::new(b"");
            let out = controller.start(0);
            assert_eq!(out[0], Output::Devices(Vec::new()));
            assert_eq!(calls(&out), [Call::Locations]);
            let out = controller.answered(Call::Locations, reply(json!([{"id": 7, "locationHiloId": "urn:7"}])), 0);
            assert_eq!(calls(&out), [Call::Negotiate]);
            let url = "https://device.hiloenergie.com/client/?hub=devicehub";
            let out = controller.answered(Call::Negotiate, reply(json!({"url": url, "accessToken": "secret"})), 0);
            assert_eq!(calls(&out), [Call::Greet]);
            let out = controller.answered(Call::Greet, reply(json!({"connectionToken": "n1"})), 0);
            let bearer = vec![("Authorization".to_owned(), "Bearer secret".to_owned())];
            assert_eq!(out, [Output::Connect(format!("{url}&id=n1"), bearer)]);
            assert_eq!(controller.opened(0), [Output::Say(hub::handshake())]);
            let out = controller.received("{}\u{1e}", 0);
            assert_eq!(out, [Output::Say(hub::subscribe("7".into()))]);
            let out = controller.received(&message("DeviceListInitialValuesReceived", devices()), 0);
            assert_eq!(calls(&out), [Call::Values]);
            assert!(!controller.link().unwrap().trouble);
            assert_eq!(out[0], Output::Save);
            let out = controller.answered(Call::Values, reply(values(21.0, "ON")), 0);
            (Self { controller, now_ms: 0 }, out)
        }

        fn say(&mut self, values: Value) -> Vec<Output> {
            self.controller.received(&message("DevicesValuesReceived", values), self.now_ms)
        }

        fn order(&mut self, order: u64, device: &str, command: Command) -> Vec<Output> {
            self.controller.command(order, &id(device), command, self.now_ms)
        }

        fn accept(&mut self, order: u64) -> Vec<Output> {
            self.controller.answered(Call::Order(order), reply(Value::Null), self.now_ms)
        }
    }

    fn target(tenths: i16) -> Command {
        Command::SetTargetTemperature(Celsius::new(tenths).unwrap())
    }

    #[test]
    fn a_house_arrives_with_its_values() {
        let (house, out) = House::open();
        let Output::Devices(all) = &out[0] else { panic!("{out:?}") };
        assert_eq!(all.iter().map(|device| device.name.as_str()).collect::<Vec<_>>(), ["Salon", "Lampe"]);
        assert!(all[0].capabilities.contains(&Capability::Consumption));
        // Sans capteur, l'humidité n'apparaît pas.
        assert!(!all[0].capabilities.contains(&Capability::Humidity));
        assert!(states(&out, "10").contains(&State::Heating(true)));
        assert!(states(&out, "11").contains(&State::Brightness(Percent::new(40).unwrap())));
        assert!(out.contains(&Output::Available(id("11"), true)));
        assert_eq!(house.controller.wake_ms(), Some(PING_MS));
    }

    #[test]
    fn a_command_waits_for_the_device() {
        let (mut house, _) = House::open();
        let out = house.order(1, "10", target(217));
        let (url, body) = sent(&out);
        assert_eq!(url, format!("{API}/Automation/v1/api/Locations/7/Devices/10/Attributes"));
        assert_eq!(body, json!({"TargetTemperature": 21.5}));
        assert!(!out.iter().any(|one| matches!(one, Output::Sent(..))));
        let wanted = target(215).target_state();
        assert_eq!(house.accept(1)[0], Output::Sent(1, wanted));
        // L'ancienne valeur arrive encore une fois : elle ne compte pas.
        house.now_ms = SOON_MS;
        assert_eq!(calls(&house.controller.timer(house.now_ms)), [Call::Values]);
        let out = house.controller.answered(Call::Values, reply(values(21.0, "ON")), house.now_ms);
        assert_eq!(states(&out, "10"), []);
        let out = house.say(json!([{"deviceId": 10, "attribute": "TargetTemperature", "value": "21.5"}]));
        assert_eq!(states(&out, "10"), [wanted]);
        // Changée depuis l'application, elle compte de nouveau.
        let out = house.say(json!([{"deviceId": 10, "attribute": "TargetTemperature", "value": 19}]));
        assert_eq!(states(&out, "10"), [target(190).target_state()]);
    }

    #[test]
    fn a_value_heard_before_the_answer_confirms_too() {
        let (mut house, _) = House::open();
        house.order(1, "11", Command::SetPower(false));
        let out = house.say(json!([{"deviceId": 11, "attribute": "OnOff", "value": false}]));
        assert_eq!(states(&out, "11"), [State::Power(false)]);
        let out = house.accept(1);
        assert_eq!(out[..2], [Output::Sent(1, State::Power(false)), Output::State(id("11"), State::Power(false))]);
        // La même valeur, demandée encore, attend d'être entendue.
        house.order(2, "11", Command::SetPower(false));
        assert_eq!(states(&house.accept(2), "11"), []);
        let out = house.say(json!([{"deviceId": 11, "attribute": "OnOff", "value": false}]));
        assert_eq!(states(&out, "11"), [State::Power(false)]);
    }

    #[test]
    fn an_ignored_command_gives_the_old_value_back() {
        let (mut house, _) = House::open();
        house.order(1, "10", target(230));
        house.accept(1);
        let mut told = Vec::new();
        for now_ms in [SOON_MS, HOLD_MS + 1_000] {
            assert_eq!(house.controller.wake_ms(), Some(now_ms));
            assert_eq!(calls(&house.controller.timer(now_ms)), [Call::Values]);
            let out = house.controller.answered(Call::Values, reply(values(20.0, "ON")), now_ms);
            told.extend(states(&out, "10"));
        }
        assert_eq!(told, [target(200).target_state()]);
        assert!(house.controller.wake_ms().unwrap() > HOLD_MS + 1_000);
    }

    #[test]
    fn a_dimmed_lamp_turns_on_and_rounds() {
        let (mut house, _) = House::open();
        house.say(json!([{"deviceId": 11, "attribute": "OnOff", "value": false}]));
        let half = Percent::new(50).unwrap();
        let out = house.order(1, "11", Command::SetBrightness(half));
        assert_eq!(sent(&out).1, json!({"OnOff": true, "Intensity": 0.5}));
        house.accept(1);
        let out = house.say(json!([{"deviceId": 11, "attribute": "Intensity", "value": 0.49}]));
        assert_eq!(states(&out, "11"), [State::Brightness(half)]);
    }

    #[test]
    fn many_commands_take_turns_and_the_last_wins() {
        let (mut house, _) = House::open();
        for order in 1..=3 {
            assert_eq!(calls(&house.order(order, "11", Command::SetPower(true))), [Call::Order(order)]);
        }
        assert_eq!(house.order(4, "11", Command::SetPower(false)), []);
        assert_eq!(house.order(5, "11", Command::SetPower(true)), [Output::Failed(4, REPLACED.into())]);
        assert_eq!(calls(&house.accept(1)), [Call::Order(5)]);
        // Une commande trop vieille ne part plus.
        assert_eq!(house.order(6, "11", Command::SetPower(false)), []);
        let out = house.controller.timer(HOLD_MS);
        assert!(out.contains(&Output::Failed(6, UNREACHABLE.into())));
    }

    #[test]
    fn a_refused_command_says_why() {
        let (mut house, _) = House::open();
        house.order(1, "10", target(230));
        let refused = Ok(Reply { status: 400, body: Vec::new() });
        let out = house.controller.answered(Call::Order(1), refused, 0);
        assert_eq!(out, [Output::Failed(1, "Hilo a refusé la commande (statut 400)".into())]);
        house.order(2, "10", target(230));
        let out = house.controller.answered(Call::Order(2), Err(Lost::Unreachable), 0);
        assert_eq!(out, [Output::Failed(2, UNREACHABLE.into())]);
        assert!(matches!(house.order(3, "99", target(230))[..], [Output::Failed(3, _)]));
    }

    #[test]
    fn a_central_thermostat_sends_everything_together() {
        let listed = Listed::read(&json!({"id": 20, "hiloId": "h", "type": "Thermostat24V"})).unwrap();
        let mut known = Known::new(listed);
        assert!(written(target(210), &known).is_err());
        known.values = Values { mode: Some("HEAT".into()), cool: Some(25.0), ..Values::default() };
        let (body, _) = written(target(210), &known).unwrap();
        assert_eq!(body, json!({"Thermostat24VMode": "HEAT", "TargetTemperature": 21.0, "CoolTemperatureSet": 25.0}));
        known.values.mode = Some("COOL".into());
        assert!(written(target(210), &known).is_err());
    }

    #[test]
    fn a_lost_connection_comes_back_without_haste() {
        let (mut house, _) = House::open();
        assert_eq!(house.controller.closed(1_000), []);
        assert_eq!(calls(&house.controller.timer(1_000 + FIRST_RETRY_MS)), [Call::Negotiate]);
        let out = house.controller.answered(Call::Negotiate, Err(Lost::Unreachable), 20_000);
        assert_eq!(out, [Output::Warning("Hilo ne répond pas (connexion)".into())]);
        assert_eq!(calls(&house.controller.timer(20_000 + FIRST_RETRY_MS)), []);
        assert_eq!(calls(&house.controller.timer(20_000 + 2 * FIRST_RETRY_MS)), [Call::Negotiate]);
        // Le journal ne répète pas la même panne.
        assert_eq!(house.controller.answered(Call::Negotiate, Err(Lost::Unreachable), 51_000), []);
    }

    #[test]
    fn the_link_says_what_is_wrong() {
        let (mut house, _) = House::open();
        let connected = Link { state: "Connectée".into(), trouble: false, devices: 2 };
        assert_eq!(house.controller.link(), Some(connected));
        assert_eq!(house.controller.link(), None);
        // La connexion ouverte suffit à garder les appareils sans la question.
        house.controller.timer(POLL_MS);
        let refused = Ok(Reply { status: 403, body: Vec::new() });
        let out = house.controller.answered(Call::Values, refused, POLL_MS);
        assert!(!out.iter().any(|one| matches!(one, Output::Available(_, false))), "{out:?}");
        assert_eq!(house.controller.link().unwrap().state, "Hilo refuse une demande (valeurs, statut 403)");

        let mut controller = Controller::new(b"");
        controller.start(0);
        controller.answered(Call::Locations, reply(json!([])), 0);
        assert_eq!(controller.link().unwrap().state, "ce compte Hilo n'a pas de logement");
        controller.hub = Hub::Greeting { url: "https://x.example.com/client/?a=secret".into(), token: "b".into() };
        controller.answered(Call::Greet, Err(Lost::Forbidden), 0);
        assert_eq!(controller.link().unwrap().state, "Genkano refuse la demande (serveur x.example.com)");
        let mut controller = Controller { located: true, hub: Hub::Shaking, ..Controller::new(b"") };
        controller.location = Some(Location { id: 7, hilo_id: "urn:7".into() });
        controller.received("{}\u{1e}", 0);
        assert_eq!(controller.link().unwrap().state, "Attend la liste des appareils");
        controller.received(&message("DeviceListInitialValuesReceived", json!([{"id": 1, "type": "Gateway"}])), 0);
        assert_eq!(controller.link().unwrap().state, "Hilo ne donne aucun appareil connu (Gateway)");
    }

    #[test]
    fn a_silent_connection_is_replaced() {
        let (mut house, _) = House::open();
        assert_eq!(house.controller.timer(PING_MS), [Output::Say(hub::ping())]);
        assert!(house.controller.timer(SILENCE_MS).contains(&Output::Hang));
    }

    #[test]
    fn the_home_is_also_asked_as_a_number() {
        let location = json!({"location": {"id": 7, "hilo_id": "urn:7"}}).to_string();
        let mut controller = Controller::new(location.as_bytes());
        controller.located = true;
        controller.hub = Hub::Shaking;
        controller.received("{}\u{1e}", 0);
        assert_eq!(controller.wake_ms(), Some(LIST_MS));
        assert!(controller.timer(LIST_MS).contains(&Output::Say(hub::subscribe(7.into()))));
        let out = controller.received("{\"type\":3,\"error\":\"non\"}\u{1e}", LIST_MS + 1);
        assert!(out.contains(&Output::Hang));
    }

    #[test]
    fn devices_survive_a_restart_without_internet() {
        let (house, _) = House::open();
        let mut controller = Controller::new(&house.controller.saved());
        assert_eq!(calls(&controller.start(0)), [Call::Locations]);
        let out = controller.answered(Call::Locations, Err(Lost::Unreachable), 0);
        assert!(matches!(&out[1], Output::Devices(all) if all.len() == 2), "{out:?}");
        assert!(out.contains(&Output::Available(id("10"), false)));
        assert_eq!(calls(&controller.timer(POLL_MS)), [Call::Locations]);
        let home = |id: u64| reply(json!([{"id": id, "locationHiloId": format!("urn:{id}")}]));
        let out = controller.answered(Call::Locations, home(7), POLL_MS);
        assert_eq!(calls(&out), [Call::Negotiate, Call::Values]);
        let out = controller.answered(Call::Values, reply(values(21.0, "ON")), POLL_MS);
        assert!(out.contains(&Output::Available(id("10"), true)));
        // Un autre compte apporte une autre maison.
        let mut other = Controller::new(&house.controller.saved());
        other.start(0);
        other.answered(Call::Locations, home(8), 0);
        assert!(other.devices.is_empty());
        // Un service en panne qui n'annonce plus rien ne vide pas la maison.
        controller.received(&message("DeviceListInitialValuesReceived", json!([])), POLL_MS);
        assert_eq!(controller.devices.len(), 2);
        assert_eq!(Controller::new(b"n'importe quoi").devices.len(), 0);
    }

    #[test]
    fn an_expired_account_keeps_its_devices_away() {
        let (house, _) = House::open();
        let mut controller = Controller::new(&house.controller.saved());
        let out = controller.expired();
        assert!(matches!(&out[0], Output::Devices(all) if all.len() == 2));
        assert!(out.contains(&Output::Available(id("11"), false)));
        assert_eq!(controller.wake_ms(), None);
        assert!(matches!(controller.command(1, &id("11"), Command::SetPower(true), 0)[..], [Output::Failed(1, _)]));
    }
}
