use std::collections::{BTreeMap, BTreeSet, VecDeque};

use genkano_model::{Capability, Command, Device, DeviceId, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::API;
use crate::device::{Part, Values, View, is_useful};
use crate::live::{self, News, Said};
use crate::product::{Kind, Product};

/// Entre deux lectures des appareils, quand la connexion annonce les changements.
const CALM_MS: u64 = 10 * 60_000;
/// Et quand elle ne les annonce pas.
const POLL_MS: u64 = 60_000;
/// Après une commande, le temps que l'appareil l'annonce de lui-même.
const SOON_MS: u64 = 4_000;
/// Une valeur d'avant la commande ne la contredit pas pendant ce temps.
const HOLD_MS: u64 = 10_000;
/// Entre deux questions sur les produits : l'hôte compte les demandes.
const LEARN_MS: u64 = 1_500;
/// Une connexion qui a tenu ce temps est revenue pour de bon.
const STEADY_MS: u64 = 60_000;
/// Certains détecteurs disent qu'ils voient quelqu'un, jamais qu'ils ne voient plus rien.
const ALONE_MS: u64 = 90_000;
const FIRST_RETRY_MS: u64 = 15_000;
const LONGEST_RETRY_MS: u64 = 15 * 60_000;
/// Lectures sans réponse avant de dire que les appareils ne répondent plus.
const FAILURES: u32 = 3;
/// Commandes envoyées à la fois. L'hôte en permet quatre, et une lecture en a besoin.
const AT_ONCE: usize = 2;
const MAX_HOMES: usize = 20;
const MAX_DEVICES: usize = 300;
/// Appareils relus en une seule demande.
const MAX_DETAILS: usize = 20;
/// Appareils suivis en un seul message.
const MAX_FOLLOWED: usize = 50;
const MAX_NAME: usize = 80;

const REPLACED: &str = "une commande plus récente l'a remplacée";
const UNREACHABLE: &str = "Tuya ne répond pas";
const GONE: &str = "cet appareil n'est plus dans le compte Tuya";

/// Ce qu'une demande au service attend en retour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// Les logements du compte.
    Homes,
    /// Les appareils d'un logement et leurs valeurs.
    Devices,
    /// Ce que sait faire un produit.
    Product,
    /// Les valeurs de quelques appareils.
    Details,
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
}

/// Une demande au service. L'hôte la signe et la chiffre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Son genre.
    pub method: Method,
    /// L'adresse complète.
    pub url: String,
    /// Le contenu, en JSON.
    pub body: Vec<u8>,
}

/// Une réponse du service, déchiffrée par l'hôte.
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
    /// Trop de demandes en peu de temps.
    Busy,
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
    /// Ouvre la connexion. Il n'y en a qu'une à la fois.
    Connect(String),
    /// Envoie un message sur la connexion.
    Say(String),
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
    /// Les appareils du compte que Genkano ne comprend pas, avec leur genre.
    pub unknown: Vec<String>,
}

/// Un appareil du compte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Listed {
    id: String,
    name: String,
    category: String,
    product: String,
}

/// Ce qui survit à un redémarrage : les appareils restent connus sans Internet.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    homes: Vec<String>,
    devices: Vec<Listed>,
    products: BTreeMap<String, Product>,
}

struct Known {
    listed: Listed,
    values: Values,
    parts: Vec<Part>,
    /// Ce que le service en dit.
    online: bool,
    told: BTreeMap<(DeviceId, Capability), State>,
    available: Option<bool>,
    /// Ses nouvelles sont demandées sur la connexion ouverte.
    followed: bool,
    /// Quand oublier la dernière présence.
    alone_ms: Option<u64>,
    /// Quand relire ses valeurs.
    again_ms: Option<u64>,
}

/// La valeur qu'une commande attend, et jusqu'à quand une autre est ignorée.
#[derive(Debug, Clone)]
struct Expected {
    state: State,
    /// Les valeurs qu'elle change.
    codes: Vec<String>,
    until_ms: u64,
}

/// Une capacité d'un appareil de la maison.
type Setting = (DeviceId, Capability);

struct Order {
    order: u64,
    device: String,
    setting: Setting,
    command: Command,
    /// Trop vieille, elle surprendrait la personne.
    until_ms: u64,
}

/// Où en est la connexion ouverte.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Live {
    #[default]
    Closed,
    Opening,
    Open {
        since_ms: u64,
    },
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

/// Les trois réponses qui décrivent un produit, dans cet ordre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lesson {
    Specs,
    Points,
    /// L'appareil a des valeurs à lui : tout s'annonce alors par son nom.
    Custom,
}

struct Learning {
    product: String,
    /// Un appareil de ce produit, à qui poser les questions.
    device: String,
    lesson: Lesson,
    found: Product,
    asking: bool,
}

/// Une lecture de tous les logements.
#[derive(Default)]
struct Listing {
    left: VecDeque<String>,
    found: Vec<(Listed, Values, bool)>,
}

/// Suit un compte Smart Life ou Tuya Smart.
#[derive(Default)]
pub struct Controller {
    /// Le compte est à relier de nouveau. L'hôte relance alors l'extension.
    expired: bool,
    homes: Vec<String>,
    /// Les logements viennent d'être redemandés.
    located: bool,
    products: BTreeMap<String, Product>,
    /// Les produits que le service n'a pas décrits. Un redémarrage les redemande.
    mute: BTreeSet<String>,
    devices: BTreeMap<String, Known>,
    /// La dernière liste donnée à la maison.
    offered: Option<Vec<Device>>,
    /// Une question sur les logements ou les appareils attend sa réponse.
    asking: bool,
    listing: Option<Listing>,
    list: Retry,
    /// Lectures de suite sans réponse.
    failures: u32,
    /// Une première réponse, bonne ou non, est arrivée.
    answered: bool,
    learning: Option<Learning>,
    learn_ms: u64,
    live: Live,
    live_retry: Retry,
    detailing: bool,
    expected: BTreeMap<Setting, Expected>,
    queue: VecDeque<Order>,
    flying: BTreeMap<u64, Order>,
    /// Ce qui empêche les lectures, puis la connexion ouverte.
    trouble: Option<String>,
    live_trouble: bool,
    /// La dernière liaison montrée.
    linked: Option<Link>,
}

/// Ce que dit une réponse, ou pourquoi elle ne sert à rien.
enum Heard {
    Said(Value),
    Refused(String),
    Lost(Lost, u16),
}

impl Controller {
    /// Reprend les appareils déjà connus.
    pub fn new(saved: &[u8]) -> Self {
        let Memory { homes, devices, products } = serde_json::from_slice(saved).unwrap_or_default();
        let mut controller = Self { homes, products, ..Self::default() };
        for listed in devices.into_iter().take(MAX_DEVICES) {
            controller.devices.insert(listed.id.clone(), Known::new(listed));
        }
        controller.sort();
        controller
    }

    /// Ce qui doit survivre à un redémarrage.
    pub fn saved(&self) -> Vec<u8> {
        let devices: Vec<_> = self.devices.values().map(|known| known.listed.clone()).collect();
        let used: BTreeSet<_> = devices.iter().map(|listed| &listed.product).collect();
        let products = self.products.iter().filter(|(id, _)| used.contains(id));
        let products = products.map(|(id, product)| (id.clone(), product.clone())).collect();
        serde_json::to_vec(&Memory { homes: self.homes.clone(), devices, products }).unwrap_or_default()
    }

    /// Commence à suivre le compte.
    pub fn start(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.offer(&mut out);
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
        let heard = heard(reply);
        match call {
            Call::Homes | Call::Devices => {
                self.asking = false;
                let result = match heard {
                    Heard::Said(result) if call == Call::Homes => self.located(&result),
                    Heard::Said(result) => self.listed(&result, now_ms, &mut out),
                    Heard::Refused(code) => Err(format!("Tuya refuse de donner les appareils ({code})")),
                    Heard::Lost(lost, status) => Err(lost_words(lost, status).into()),
                };
                match result {
                    Ok(()) => self.trouble = None,
                    Err(trouble) => self.failed(trouble, now_ms, &mut out),
                }
            }
            Call::Product => self.learned(heard, now_ms, &mut out),
            Call::Details => {
                self.detailing = false;
                if let Heard::Said(result) = heard {
                    for raw in result.as_array().into_iter().flatten() {
                        let Some(id) = raw["id"].as_str() else { continue };
                        self.absorb(id, values(&raw["status"]), now_ms, &mut out);
                    }
                }
            }
            Call::Order(order) => self.ordered(order, &heard, now_ms, &mut out),
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// La connexion est ouverte.
    pub fn opened(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.live = Live::Open { since_ms: now_ms };
        self.live_trouble = false;
        out.push(Output::Say(live::follow(&self.homes, &[])));
        // Ce qui a changé pendant la coupure n'est pas répété.
        self.list.at_ms = self.list.at_ms.min(now_ms.saturating_add(SOON_MS));
        self.advance(now_ms, &mut out);
        out
    }

    /// La connexion ne s'est pas ouverte, ou s'est coupée.
    pub fn closed(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let steady = matches!(self.live, Live::Open { since_ms } if now_ms >= since_ms.saturating_add(STEADY_MS));
        self.live = Live::Closed;
        self.devices.values_mut().for_each(|known| known.followed = false);
        if steady {
            // L'hôte la ferme lui-même quand son accès se termine.
            self.live_retry = Retry { at_ms: now_ms.saturating_add(1_000), ..Retry::default() };
        } else {
            self.live_retry.later(now_ms);
            if !std::mem::replace(&mut self.live_trouble, true) {
                out.push(Output::Warning("Tuya n'annonce pas les changements : ils sont relus chaque minute".into()));
            }
        }
        self.list.at_ms = self.list.at_ms.min(now_ms.saturating_add(POLL_MS));
        out
    }

    /// Un message de la connexion.
    pub fn received(&mut self, text: &str, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        if let Some((id, news)) = live::read(text) {
            self.told(&id, news, now_ms, &mut out);
        }
        self.advance(now_ms, &mut out);
        out
    }

    fn told(&mut self, id: &str, news: News, now_ms: u64, out: &mut Vec<Output>) {
        let Some(known) = self.devices.get_mut(id) else {
            // Un appareil qui arrive se présente à la prochaine lecture.
            if matches!(news, News::Moved | News::Online(true)) {
                self.list.at_ms = self.list.at_ms.min(now_ms.saturating_add(SOON_MS));
            }
            return;
        };
        match news {
            News::Values(all) => {
                let product = self.products.get(&known.listed.product);
                let read = |said| match said {
                    Said::Code(code, value) => is_useful(&code).then_some((code, value)),
                    Said::Point(number, value) => product?.points.get(&number)?.read(&value),
                };
                let new: Values = all.into_iter().filter_map(read).collect();
                let silent = matches!(product.and_then(|product| product.kind("pir")),
                    Some(Kind::Choice(all)) if all.len() < 2);
                if silent && new.get("pir").is_some_and(|value| value == "pir") {
                    known.alone_ms = Some(now_ms.saturating_add(ALONE_MS));
                }
                self.absorb(id, new, now_ms, out);
            }
            News::Online(online) => {
                known.online = online;
                known.available(online, out);
            }
            News::Named(name) => {
                known.listed.name = shortened(&name);
                out.push(Output::Save);
                self.offer(out);
            }
            News::Moved => self.list.at_ms = self.list.at_ms.min(now_ms.saturating_add(SOON_MS)),
        }
    }

    /// Une commande de la maison.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        if self.expired {
            return vec![unlinked(order)];
        }
        let mut out = Vec::new();
        let owner = self.devices.values().find(|known| known.part(device).is_some());
        let Some(owner) = owner.map(|known| known.listed.id.clone()) else {
            return vec![Output::Failed(order, GONE.into())];
        };
        // Un doigt qui glisse n'envoie que sa dernière valeur.
        let setting = (device.clone(), command.target_state().capability());
        if let Some(at) = self.queue.iter().position(|one| one.setting == setting)
            && let Some(old) = self.queue.remove(at)
        {
            out.push(Output::Failed(old.order, REPLACED.into()));
        }
        let until_ms = now_ms.saturating_add(HOLD_MS);
        self.queue.push_back(Order { order, device: owner, setting, command, until_ms });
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
        let list = (!self.asking).then_some(self.list.at_ms);
        let learning = self.learning.as_ref().is_some_and(|learning| learning.asking);
        let learn = (!learning && (self.learning.is_some() || self.stranger().is_some())).then_some(self.learn_ms);
        let live = (self.located && self.live == Live::Closed).then_some(self.live_retry.at_ms);
        let again = self.devices.values().filter_map(|known| known.again_ms.filter(|_| !self.detailing)).min();
        let alone = self.devices.values().filter_map(|known| known.alone_ms).min();
        let order = self.queue.iter().map(|order| order.until_ms).min();
        [list, learn, live, again, alone, order].into_iter().flatten().min()
    }

    /// Fait tout ce qui est dû.
    fn advance(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if self.expired {
            return;
        }
        let (late, queue) = std::mem::take(&mut self.queue).into_iter().partition(|one| one.until_ms <= now_ms);
        self.queue = queue;
        let late: VecDeque<Order> = late;
        out.extend(late.into_iter().map(|old| Output::Failed(old.order, UNREACHABLE.into())));
        while self.flying.len() < AT_ONCE
            && let Some(at) = self.ready()
            && let Some(order) = self.queue.remove(at)
        {
            self.fly(order, now_ms, out);
        }
        self.read_again(now_ms, out);
        if !self.asking && now_ms >= self.list.at_ms {
            self.asking = true;
            if self.located {
                let listing = self
                    .listing
                    .get_or_insert_with(|| Listing { left: self.homes.iter().cloned().collect(), found: Vec::new() });
                if let Some(home) = listing.left.front() {
                    out.push(get(Call::Devices, &format!("/v1.0/m/life/ha/home/devices?homeId={home}")));
                }
            } else {
                out.push(get(Call::Homes, "/v1.0/m/life/users/homes"));
            }
        }
        self.learn(now_ms, out);
        if self.located && self.live == Live::Closed && now_ms >= self.live_retry.at_ms {
            self.live = Live::Opening;
            out.push(Output::Connect(format!("{API}/v1.0/m/life/ha/access/config")));
        }
        if matches!(self.live, Live::Open { .. }) {
            let mut new = Vec::new();
            for known in self.devices.values_mut().filter(|known| !known.followed) {
                if let Some(product) = self.products.get(&known.listed.product) {
                    known.followed = true;
                    if !known.parts.is_empty() {
                        new.push((known.listed.id.as_str(), !product.points.is_empty()));
                    }
                }
            }
            out.extend(new.chunks(MAX_FOLLOWED).map(|some| Output::Say(live::follow(&[], some))));
        }
        let alone = self.devices.values_mut().filter(|known| known.alone_ms.is_some_and(|at| now_ms >= at));
        let alone: Vec<_> = alone.map(|known| (known.alone_ms.take(), known.listed.id.clone()).1).collect();
        for id in alone {
            self.absorb(&id, Values::from([("pir".into(), json!("none"))]), now_ms, out);
        }
    }

    /// La première commande que rien ne retient : deux valeurs de la même chose
    /// partent l'une après l'autre.
    fn ready(&self) -> Option<usize> {
        self.queue.iter().position(|one| self.flying.values().all(|other| other.setting != one.setting))
    }

    /// Relit les appareils qui n'ont pas annoncé leur dernière commande.
    fn read_again(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if self.detailing {
            return;
        }
        let due = self.devices.values_mut().filter(|known| known.again_ms.is_some_and(|at| now_ms >= at));
        let due: Vec<_> =
            due.take(MAX_DETAILS).map(|known| (known.again_ms.take(), known.listed.id.clone()).1).collect();
        if due.is_empty() {
            return;
        }
        // Une dernière fois, si la commande n'est toujours pas suivie.
        for ((device, _), expected) in &self.expected {
            let owner = self.devices.values_mut().find(|known| known.part(device).is_some());
            if let Some(known) = owner.filter(|known| due.contains(&known.listed.id) && expected.until_ms > now_ms) {
                known.again_ms = Some(expected.until_ms);
            }
        }
        self.detailing = true;
        out.push(get(Call::Details, &format!("/v1.0/m/life/ha/devices/detail?devIds={}", due.join(","))));
    }

    fn located(&mut self, result: &Value) -> Result<(), String> {
        let read = |raw: &Value| match &raw["ownerId"] {
            Value::Number(id) => Some(id.to_string()),
            Value::String(id) => Some(id.clone()),
            _ => None,
        };
        let homes = result.as_array().into_iter().flatten().filter_map(read).filter(|id| is_plain(id));
        let homes: Vec<_> = homes.take(MAX_HOMES).collect();
        if homes.is_empty() {
            return Err("ce compte n'a pas de logement dans l'application".into());
        }
        self.homes = homes;
        self.located = true;
        Ok(())
    }

    /// Les appareils d'un logement. Le dernier logement termine la lecture.
    fn listed(&mut self, result: &Value, now_ms: u64, out: &mut Vec<Output>) -> Result<(), String> {
        let Some(all) = result.as_array() else { return Err("Tuya n'a pas donné la liste des appareils".into()) };
        let Some(listing) = self.listing.as_mut() else { return Ok(()) };
        listing.left.pop_front();
        for raw in all {
            let text = |name: &str| raw[name].as_str().unwrap_or_default().to_owned();
            let listed = Listed {
                id: text("id"),
                name: shortened(&text("name")),
                category: text("category"),
                product: text("product_id"),
            };
            let online = raw["online"].as_bool().unwrap_or(true);
            if is_plain(&listed.id) && is_plain(&listed.product) {
                listing.found.push((listed, values(&raw["status"]), online));
            }
        }
        if !listing.left.is_empty() {
            return Ok(());
        }
        let found = self.listing.take().unwrap_or_default().found;
        self.failures = 0;
        let calm = matches!(self.live, Live::Open { .. });
        self.list = Retry { at_ms: now_ms.saturating_add(if calm { CALM_MS } else { POLL_MS }), ..Retry::default() };
        self.answered = true;
        // Une panne du service ne vide pas la maison.
        if found.is_empty() && !self.devices.is_empty() {
            return Ok(());
        }
        self.replace(found, now_ms, out);
        Ok(())
    }

    fn replace(&mut self, found: Vec<(Listed, Values, bool)>, now_ms: u64, out: &mut Vec<Output>) {
        let before: Vec<_> = self.devices.values().map(|known| known.listed.clone()).collect();
        let mut old = std::mem::take(&mut self.devices);
        let mut read = Vec::new();
        for (listed, values, online) in found.into_iter().take(MAX_DEVICES) {
            let id = listed.id.clone();
            let known = match old.remove(&id) {
                Some(known) => Known { listed, online, ..known },
                None => Known { online, ..Known::new(listed) },
            };
            self.devices.insert(id.clone(), known);
            read.push((id, values));
        }
        self.sort();
        if !before.iter().eq(self.devices.values().map(|known| &known.listed)) {
            out.push(Output::Save);
        }
        for (id, mut values) in read {
            // Cette liste garde la dernière présence pour toujours.
            let alone = self.devices.get(&id).is_some_and(|known| known.alone_ms.is_none());
            let product = self.devices.get(&id).and_then(|known| self.products.get(&known.listed.product));
            let kind = product.and_then(|product| product.kind("pir"));
            if matches!(kind, Some(Kind::Choice(all)) if all.len() < 2) && values.contains_key("pir") {
                values.insert("pir".into(), json!(if alone { "none" } else { "pir" }));
            }
            self.absorb(&id, values, now_ms, out);
        }
        self.offer(out);
        for known in self.devices.values_mut() {
            known.available(known.online, out);
        }
    }

    /// Ce que chaque appareil donne à la maison, d'après son produit.
    fn sort(&mut self) {
        for known in self.devices.values_mut() {
            let product = self.products.get(&known.listed.product);
            known.parts = product.map(|product| known.view(product).parts()).unwrap_or_default();
        }
    }

    fn failed(&mut self, trouble: String, now_ms: u64, out: &mut Vec<Output>) {
        self.listing = None;
        self.failures += 1;
        self.list.later(now_ms);
        if self.trouble.as_ref() != Some(&trouble) {
            out.push(Output::Warning(trouble.clone()));
            self.trouble = Some(trouble);
        }
        // La connexion ouverte donne aussi des nouvelles : elle suffit à les garder.
        let calm = matches!(self.live, Live::Open { .. });
        if !calm && (self.failures >= FAILURES || !self.answered) {
            self.lose_everyone(out);
        }
    }

    /// Un appareil dont le produit est encore inconnu.
    fn stranger(&self) -> Option<&Listed> {
        let strange = |id: &String| !self.products.contains_key(id) && !self.mute.contains(id);
        self.devices.values().map(|known| &known.listed).find(|listed| strange(&listed.product))
    }

    fn learn(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if now_ms < self.learn_ms {
            return;
        }
        if self.learning.is_none()
            && let Some(Listed { id, product, .. }) = self.stranger()
        {
            self.learning = Some(Learning {
                product: product.clone(),
                device: id.clone(),
                lesson: Lesson::Specs,
                found: Product::default(),
                asking: false,
            });
        }
        let Some(learning) = self.learning.as_mut().filter(|learning| !learning.asking) else { return };
        learning.asking = true;
        self.learn_ms = now_ms.saturating_add(LEARN_MS);
        let id = &learning.device;
        let path = match learning.lesson {
            Lesson::Specs => format!("/v1.1/m/life/{id}/specifications"),
            Lesson::Points => format!("/v1.0/m/life/devices/{id}/status"),
            Lesson::Custom => format!("/v1.0/m/life/ha/{id}/code/custom-type"),
        };
        out.push(get(Call::Product, &path));
    }

    fn learned(&mut self, heard: Heard, now_ms: u64, out: &mut Vec<Output>) {
        let Some(mut learning) = self.learning.take() else { return };
        learning.asking = false;
        match (heard, learning.lesson) {
            (Heard::Lost(..), _) => {
                self.learn_ms = now_ms.saturating_add(FIRST_RETRY_MS);
                self.learning = Some(learning);
                return;
            }
            (Heard::Refused(code), Lesson::Specs) => {
                out.push(Output::Warning(format!("Tuya ne décrit pas le produit {} ({code})", learning.product)));
                self.mute.insert(learning.product);
                return;
            }
            (Heard::Said(result), Lesson::Specs) => {
                learning.found.specify(&result);
                learning.lesson = Lesson::Points;
                self.learning = Some(learning);
                return;
            }
            (Heard::Said(result), Lesson::Points) => {
                learning.found.number(&result);
                if !learning.found.points.is_empty() {
                    learning.lesson = Lesson::Custom;
                    self.learning = Some(learning);
                    return;
                }
            }
            (Heard::Said(result), Lesson::Custom) => {
                if result == true {
                    learning.found.points.clear();
                }
            }
            // Sans numéros, les changements se lisent par leur nom.
            (Heard::Refused(_), Lesson::Points | Lesson::Custom) => {}
        }
        let product = learning.product;
        self.products.insert(product.clone(), learning.found);
        self.sort();
        out.push(Output::Save);
        self.offer(out);
        let same = self.devices.values_mut().filter(|known| known.listed.product == product);
        let same: Vec<_> = same.map(|known| (known.listed.id.clone(), known.values.clone())).collect();
        for (id, values) in same {
            self.absorb(&id, values, now_ms, out);
            if let Some(known) = self.devices.get_mut(&id).filter(|_| self.answered) {
                known.available = None;
                known.available(known.online, out);
            }
        }
    }

    /// Retient des valeurs, puis annonce ce que la maison doit savoir.
    fn absorb(&mut self, id: &str, new: Values, now_ms: u64, out: &mut Vec<Output>) {
        let Some(known) = self.devices.get_mut(id) else { return };
        let said: BTreeSet<_> = new.keys().cloned().collect();
        known.values.extend(new);
        let Some(product) = self.products.get(&known.listed.product) else { return };
        let view = known.view(product);
        let states = known.parts.iter().filter_map(|part| Some((part.id(id)?, part.states(view))));
        let states: Vec<_> =
            states.flat_map(|(id, all)| all.into_iter().map(move |state| (id.clone(), state))).collect();
        for (device, mut state) in states {
            let setting = (device.clone(), state.capability());
            let mut confirms = false;
            if let Some(expected) = self.expected.get(&setting) {
                // La valeur d'avant n'est pas une confirmation : il faut l'avoir entendue.
                confirms = near(expected.state, state) && expected.codes.iter().any(|code| said.contains(code));
                if confirms {
                    state = expected.state;
                    self.expected.remove(&setting);
                } else if now_ms < expected.until_ms && !matches!(state, State::CoverPosition(_)) {
                    continue;
                }
            }
            if known.told.insert(setting, state) != Some(state) || confirms {
                out.push(Output::State(device, state));
            }
        }
    }

    /// Donne la liste à la maison, si elle a changé.
    fn offer(&mut self, out: &mut Vec<Output>) {
        let all: Vec<_> = self.devices.values().flat_map(|known| known.offered(&self.products)).collect();
        if self.offered.as_ref() != Some(&all) {
            out.push(Output::Devices(all.clone()));
            self.offered = Some(all);
        }
    }

    /// Où en est la liaison, à montrer à la personne. Rend `None` si rien n'a changé.
    pub fn link(&mut self) -> Option<Link> {
        let state = match (&self.trouble, self.live) {
            _ if self.expired => "Compte à relier de nouveau",
            (Some(trouble), _) => trouble,
            _ if !self.answered => "Se connecte",
            _ if self.learning.is_some() || self.stranger().is_some() => "Découvre les appareils",
            (None, Live::Open { .. }) => "Connectée",
            _ if self.live_trouble => "Connectée, mais les changements arrivent chaque minute",
            _ => "Se connecte",
        };
        let trouble = self.expired || self.trouble.is_some() || self.live_trouble;
        let lost = self.devices.values().filter(|known| {
            let product = &known.listed.product;
            known.parts.is_empty() && (self.products.contains_key(product) || self.mute.contains(product))
        });
        let unknown = lost.map(|known| format!("{} ({})", known.listed.name, known.listed.category)).collect();
        let devices = self.offered.as_ref().map_or(0, Vec::len);
        let link = Link { state: state.into(), trouble, devices, unknown };
        (self.linked.as_ref() != Some(&link)).then(|| self.linked.insert(link).clone())
    }

    fn lose_everyone(&mut self, out: &mut Vec<Output>) {
        self.devices.values_mut().for_each(|known| known.available(false, out));
    }

    /// Envoie une commande.
    fn fly(&mut self, order: Order, now_ms: u64, out: &mut Vec<Output>) {
        let known = self.devices.get(&order.device);
        let product = known.and_then(|known| self.products.get(&known.listed.product));
        let Some((known, product)) = known.zip(product) else {
            return out.push(Output::Failed(order.order, GONE.into()));
        };
        let Some(part) = known.part(&order.setting.0) else {
            return out.push(Output::Failed(order.order, GONE.into()));
        };
        let (changes, state) = match part.write(known.view(product), order.command) {
            Ok(written) => written,
            Err(reason) => return out.push(Output::Failed(order.order, reason.into())),
        };
        let commands: Vec<_> = changes.iter().map(|(code, value)| json!({"code": code, "value": value})).collect();
        let request = Request {
            method: Method::Post,
            url: format!("{API}/v1.1/m/thing/{}/commands", order.device),
            body: json!({"commands": commands}).to_string().into_bytes(),
        };
        out.push(Output::Fetch(Call::Order(order.order), request));
        // Une valeur reçue avant la réponse compte déjà.
        let codes = changes.into_iter().map(|(code, _)| code).collect();
        let expected = Expected { state, codes, until_ms: now_ms.saturating_add(2 * HOLD_MS) };
        self.expected.insert(order.setting.clone(), expected);
        self.flying.insert(order.order, order);
    }

    /// La réponse à une commande.
    fn ordered(&mut self, order: u64, heard: &Heard, now_ms: u64, out: &mut Vec<Output>) {
        let Some(Order { device, setting, .. }) = self.flying.remove(&order) else { return };
        let reason = match heard {
            Heard::Said(_) => None,
            Heard::Refused(code) => Some(format!("Tuya a refusé la commande ({code})")),
            Heard::Lost(lost, status) => Some(lost_words(*lost, *status).into()),
        };
        if let Some(reason) = reason {
            self.expected.remove(&setting);
            return out.push(Output::Failed(order, reason));
        }
        let Some(known) = self.devices.get_mut(&device) else {
            return out.push(Output::Failed(order, GONE.into()));
        };
        if let Some(expected) = self.expected.get_mut(&setting) {
            expected.until_ms = now_ms.saturating_add(HOLD_MS);
            out.push(Output::Sent(order, expected.state));
            known.again_ms = Some(now_ms.saturating_add(SOON_MS));
        } else if let Some(state) = known.told.get(&setting) {
            // L'appareil a répondu plus vite que le service.
            out.extend([Output::Sent(order, *state), Output::State(setting.0, *state)]);
        }
    }
}

impl Known {
    fn new(listed: Listed) -> Self {
        Self {
            listed,
            values: Values::new(),
            parts: Vec::new(),
            online: true,
            told: BTreeMap::new(),
            available: None,
            followed: false,
            alone_ms: None,
            again_ms: None,
        }
    }

    fn view<'a>(&'a self, product: &'a Product) -> View<'a> {
        View { category: &self.listed.category, product, values: &self.values }
    }

    fn part(&self, device: &DeviceId) -> Option<&Part> {
        self.parts.iter().find(|part| part.id(&self.listed.id).as_ref() == Some(device))
    }

    fn offered(&self, products: &BTreeMap<String, Product>) -> Vec<Device> {
        let Some(product) = products.get(&self.listed.product) else { return Vec::new() };
        let offered = |part: &Part| part.offered(&self.listed.id, &self.listed.name, self.view(product));
        self.parts.iter().filter_map(offered).collect()
    }

    fn available(&mut self, online: bool, out: &mut Vec<Output>) {
        if self.available.replace(online) != Some(online) {
            let all = self.parts.iter().filter_map(|part| part.id(&self.listed.id));
            out.extend(all.map(|id| Output::Available(id, online)));
        }
    }
}

/// L'appareil range parfois une valeur dans ses propres crans.
fn near(expected: State, said: State) -> bool {
    match (expected, said) {
        (State::Brightness(expected), State::Brightness(said)) => expected.get().abs_diff(said.get()) <= 2,
        (State::ColorTemperature(expected), State::ColorTemperature(said)) => expected.get().abs_diff(said.get()) <= 5,
        (State::Color(expected), State::Color(said)) => expected.is_near(said),
        (State::CoverPosition(expected), State::CoverPosition(said)) => expected.get().abs_diff(said.get()) <= 2,
        _ => expected == said,
    }
}

/// Un identifiant qui peut entrer dans une adresse.
fn is_plain(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn shortened(name: &str) -> String {
    let name: String = name.trim().chars().filter(|one| !one.is_control()).take(MAX_NAME).collect();
    if name.is_empty() { "Appareil Tuya".into() } else { name }
}

/// Les valeurs utiles d'une liste.
fn values(all: &Value) -> Values {
    let read = |raw: &Value| {
        let code = raw["code"].as_str().filter(|code| is_useful(code))?;
        Some((code.to_owned(), raw.get("value").filter(|value| !value.is_null())?.clone()))
    };
    all.as_array().into_iter().flatten().filter_map(read).collect()
}

fn heard(reply: Result<Reply, Lost>) -> Heard {
    let Reply { status, body } = match reply {
        Ok(reply) => reply,
        Err(lost) => return Heard::Lost(lost, 0),
    };
    let Ok(answer) = serde_json::from_slice::<Value>(&body) else { return Heard::Lost(Lost::Unreachable, status) };
    if answer["success"] == true {
        return Heard::Said(answer["result"].clone());
    }
    let code = answer["code"].as_str().map_or_else(|| answer["code"].to_string(), str::to_owned);
    Heard::Refused(code.chars().filter(|one| one.is_ascii_graphic()).take(40).collect())
}

fn lost_words(lost: Lost, status: u16) -> &'static str {
    match lost {
        Lost::Unreachable if status != 0 => "Tuya a donné une réponse illisible",
        Lost::Unreachable => UNREACHABLE,
        Lost::TooSlow => "Tuya répond trop lentement",
        Lost::TooBig => "Tuya répond trop longuement",
        Lost::Busy => "trop de demandes en peu de temps",
        Lost::Forbidden => "Genkano refuse la demande",
    }
}

fn unlinked(order: u64) -> Output {
    Output::Failed(order, "le compte Tuya est à relier de nouveau, dans l'écran Extensions".into())
}

fn get(call: Call, path: &str) -> Output {
    Output::Fetch(call, Request { method: Method::Get, url: format!("{API}{path}"), body: Vec::new() })
}

#[cfg(test)]
mod tests {
    use genkano_model::Percent;

    use super::*;

    fn good(result: Value) -> Result<Reply, Lost> {
        let body = json!({"success": true, "result": result, "t": 1}).to_string().into_bytes();
        Ok(Reply { status: 200, body })
    }

    fn refused(code: &str) -> Result<Reply, Lost> {
        let body = json!({"success": false, "code": code, "msg": "non"}).to_string().into_bytes();
        Ok(Reply { status: 200, body })
    }

    fn device(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    /// Le service, joué par l'essai.
    struct House {
        controller: Controller,
        now_ms: u64,
        out: Vec<Output>,
        down: bool,
        on: bool,
    }

    impl House {
        fn new(saved: &[u8]) -> Self {
            Self { controller: Controller::new(saved), now_ms: 1_000, out: Vec::new(), down: false, on: false }
        }

        fn reply(&self, url: &str) -> Result<Reply, Lost> {
            let spec = |code: &str, kind: &str, values: Value| json!({"code": code, "type": kind, "values": values.to_string()});
            let point = |id: u64, code: &str| {
                json!({"dpId": id, "statusCode": code, "statusFormat": format!("{{\"{code}\":\"$\"}}"),
                    "valueConvert": "default", "supportLocal": true})
            };
            let strip = || json!([{"code": "switch_1", "value": self.on}, {"code": "switch_2", "value": false}]);
            let path = url.strip_prefix(API).unwrap();
            match path {
                _ if self.down => Err(Lost::Unreachable),
                "/v1.0/m/life/users/homes" => good(json!([{"ownerId": 77, "name": "Maison"}])),
                "/v1.0/m/life/ha/home/devices?homeId=77" => good(json!([
                    {"id": "strip1", "name": "Multiprise", "category": "cz", "product_id": "p1", "online": true,
                        "local_key": "secret", "status": strip()},
                    {"id": "pir1", "name": "Couloir", "category": "pir", "product_id": "p2", "online": true,
                        "status": [{"code": "pir", "value": "pir"}]},
                    {"id": "robot1", "name": "Robot", "category": "sd", "product_id": "p3", "online": true,
                        "status": []},
                ])),
                "/v1.1/m/life/strip1/specifications" => {
                    let all = [spec("switch_1", "Boolean", json!({})), spec("switch_2", "Boolean", json!({}))];
                    good(json!({"functions": all, "status": all}))
                }
                "/v1.0/m/life/devices/strip1/status" => {
                    good(json!({"dpStatusRelationDTOS": [point(1, "switch_1"), point(2, "switch_2")]}))
                }
                "/v1.1/m/life/pir1/specifications" => {
                    good(json!({"status": [spec("pir", "Enum", json!({"range": ["pir"]}))]}))
                }
                "/v1.0/m/life/ha/strip1/code/custom-type" => good(json!(false)),
                "/v1.1/m/life/robot1/specifications" => refused("2009"),
                "/v1.0/m/life/devices/pir1/status" => good(json!({"dpStatusRelationDTOS": []})),
                "/v1.0/m/life/ha/devices/detail?devIds=strip1" => good(json!([{"id": "strip1", "status": strip()}])),
                "/v1.1/m/thing/strip1/commands" => good(json!(true)),
                other => panic!("demande imprévue : {other}"),
            }
        }

        /// Répond à tout, et garde ce que la maison entend.
        fn follow(&mut self, outputs: Vec<Output>) {
            let mut left = VecDeque::from(outputs);
            while let Some(output) = left.pop_front() {
                match output {
                    Output::Fetch(call, request) => {
                        let reply = self.reply(&request.url);
                        self.out.push(Output::Fetch(call, request));
                        left.extend(self.controller.answered(call, reply, self.now_ms));
                    }
                    other => self.out.push(other),
                }
            }
        }

        fn pass(&mut self, ms: u64) {
            let end = self.now_ms + ms;
            while let Some(at) = self.controller.wake_ms().filter(|at| *at <= end) {
                self.now_ms = self.now_ms.max(at);
                let outputs = self.controller.timer(self.now_ms);
                assert!(!outputs.is_empty() || self.controller.wake_ms() > Some(self.now_ms), "tourne en rond");
                self.follow(outputs);
            }
            self.now_ms = end;
        }

        fn ready() -> Self {
            let mut house = Self::new(&[]);
            let outputs = house.controller.start(house.now_ms);
            house.follow(outputs);
            house.pass(10_000);
            let outputs = house.controller.opened(house.now_ms);
            house.follow(outputs);
            house.pass(10_000);
            house
        }

        fn states(&mut self) -> Vec<(String, State)> {
            let all = std::mem::take(&mut self.out).into_iter();
            let read = |one| if let Output::State(id, state) = one { Some((id.into(), state)) } else { None };
            all.filter_map(read).collect()
        }

        fn hear(&mut self, message: Value) {
            let outputs = self.controller.received(&message.to_string(), self.now_ms);
            self.follow(outputs);
        }
    }

    fn said(id: &str, status: Value) -> Value {
        json!({"protocol": 4, "data": {"devId": id, "status": status}})
    }

    #[test]
    fn a_new_account_shows_its_devices() {
        let mut house = House::ready();
        let connected = format!("{API}/v1.0/m/life/ha/access/config");
        assert!(house.out.contains(&Output::Connect(connected)));
        let said = [live::follow(&["77".into()], &[]), live::follow(&[], &[("pir1", false), ("strip1", true)])];
        assert!(said.into_iter().all(|text| house.out.contains(&Output::Say(text))));
        let offered = house.controller.offered.as_ref().unwrap();
        let names: Vec<_> = offered.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(names, ["Couloir", "Multiprise", "Multiprise 2"]);
        assert!(house.out.contains(&Output::Available(device("strip1-switch_2"), true)));
        let link = house.controller.link().unwrap();
        assert_eq!((link.state.as_str(), link.trouble, link.devices), ("Connectée", false, 3));
        assert_eq!(link.unknown, ["Robot (sd)"]);
        // La dernière présence d'une liste n'en est pas une.
        assert!(house.states().contains(&("pir1".into(), State::Occupancy(false))));
        // La clé locale d'un appareil n'est jamais gardée.
        assert!(!String::from_utf8(house.controller.saved()).unwrap().contains("secret"));
    }

    #[test]
    fn a_command_is_confirmed_by_the_device() {
        let mut house = House::ready();
        house.out.clear();
        let outputs = house.controller.command(5, &device("strip1"), Command::SetPower(true), house.now_ms);
        house.follow(outputs);
        let Output::Fetch(Call::Order(5), request) = &house.out[0] else { panic!("{:?}", house.out) };
        assert_eq!(request.body, br#"{"commands":[{"code":"switch_1","value":true}]}"#);
        assert_eq!(house.out[1..], [Output::Sent(5, State::Power(true))]);
        house.hear(said("strip1", json!([{"dpId": 2, "value": false}])));
        assert_eq!(house.states(), []);
        house.hear(said("strip1", json!([{"dpId": 1, "value": true}])));
        assert_eq!(house.states(), [("strip1".into(), State::Power(true))]);
    }

    #[test]
    fn a_silent_device_is_read_again() {
        let mut house = House::ready();
        house.out.clear();
        let outputs = house.controller.command(5, &device("strip1"), Command::SetPower(true), house.now_ms);
        house.follow(outputs);
        // Le service n'a d'abord que la valeur d'avant.
        house.pass(SOON_MS);
        assert_eq!(house.states(), []);
        house.on = true;
        house.pass(HOLD_MS);
        assert_eq!(house.states(), [("strip1".into(), State::Power(true))]);
    }

    #[test]
    fn a_sliding_finger_sends_its_last_value() {
        let mut house = House::ready();
        let mut send =
            |order, on| house.controller.command(order, &device("strip1"), Command::SetPower(on), house.now_ms);
        assert_eq!(send(1, true).len(), 1);
        assert_eq!(send(2, false), []);
        assert_eq!(send(3, true), [Output::Failed(2, REPLACED.into())]);
        let outputs = house.controller.answered(Call::Order(1), refused("2008"), house.now_ms);
        assert_eq!(outputs[0], Output::Failed(1, "Tuya a refusé la commande (2008)".into()));
        assert!(matches!(outputs[1], Output::Fetch(Call::Order(3), _)));
        let bright = Command::SetBrightness(Percent::MAX);
        let outputs = house.controller.command(4, &device("strip1"), bright, house.now_ms);
        assert!(matches!(outputs[..], [Output::Failed(4, _)]), "{outputs:?}");
    }

    #[test]
    fn a_detector_forgets_who_left() {
        let mut house = House::ready();
        house.out.clear();
        house.hear(said("pir1", json!([{"code": "pir", "value": "pir"}])));
        assert_eq!(house.states(), [("pir1".into(), State::Occupancy(true))]);
        house.pass(ALONE_MS);
        assert_eq!(house.states(), [("pir1".into(), State::Occupancy(false))]);
    }

    #[test]
    fn known_devices_stay_without_internet() {
        let saved = House::ready().controller.saved();
        let mut house = House::new(&saved);
        house.down = true;
        let outputs = house.controller.start(house.now_ms);
        house.follow(outputs);
        assert!(matches!(&house.out[0], Output::Devices(all) if all.len() == 3));
        assert!(house.out.contains(&Output::Available(device("strip1"), false)));
        assert_eq!(house.controller.link().unwrap().state, UNREACHABLE);
        house.down = false;
        house.pass(FIRST_RETRY_MS + 1_000);
        assert!(house.out.contains(&Output::Available(device("strip1"), true)));
        // Le produit est déjà connu : rien n'est redemandé.
        let asked =
            |one: &Output| matches!(one, Output::Fetch(Call::Product, request) if request.url.contains("strip1"));
        assert!(!house.out.iter().any(asked));
    }

    #[test]
    fn a_cut_connection_comes_back() {
        let mut house = House::ready();
        house.pass(STEADY_MS);
        house.out.clear();
        let outputs = house.controller.closed(house.now_ms);
        house.follow(outputs);
        house.pass(1_000);
        assert!(matches!(house.out[..], [Output::Connect(_)]), "{:?}", house.out);
        // Elle ne s'ouvre plus : les valeurs se relisent, et la carte le dit.
        let outputs = house.controller.closed(house.now_ms);
        house.follow(outputs);
        assert!(house.controller.link().unwrap().trouble);
        house.on = true;
        house.pass(POLL_MS);
        assert_eq!(house.states(), [("strip1".into(), State::Power(true))]);
    }

    #[test]
    fn a_device_can_leave_and_come_back() {
        let mut house = House::ready();
        house.out.clear();
        let about = |code: &str| json!({"protocol": 20, "data": {"bizCode": code, "bizData": {"devId": "strip1", "name": "Bureau"}}});
        house.hear(about("offline"));
        assert_eq!(house.out.len(), 2);
        assert!(house.out.contains(&Output::Available(device("strip1"), false)));
        house.hear(about("nameUpdate"));
        let renamed =
            |one: &Output| matches!(one, Output::Devices(all) if all.iter().any(|one| one.name == "Bureau 2"));
        assert!(house.out.iter().any(renamed));
        let outputs = house.controller.expired();
        assert!(!outputs.is_empty() && house.controller.wake_ms().is_none());
        let outputs = house.controller.command(9, &device("strip1"), Command::SetPower(true), house.now_ms);
        assert!(matches!(outputs[..], [Output::Failed(9, _)]));
    }
}
