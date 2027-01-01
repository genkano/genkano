use std::collections::{BTreeMap, VecDeque};

use genkano_model::{Command, Device, DeviceId, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::API;
use crate::device::{Kind, Listed, read};
use crate::signal::{self, Signal};

/// Entre deux lectures de la liste, puis d'une même prise. Wyze limite les demandes de
/// chaque compte, et rien n'annonce un changement fait ailleurs.
const LIST_MS: u64 = 5 * 60_000;
const PLUG_MS: u64 = 60_000;
/// Beaucoup de prises se lisent moins souvent : une demande toutes les 3 secondes au plus.
const PACE_MS: u64 = 3_000;
/// Après une commande, le temps que la prise la suive.
const SOON_MS: u64 = 2_500;
/// Une valeur d'avant la commande ne la contredit pas pendant ce temps.
const HOLD_MS: u64 = 9_000;
const FIRST_RETRY_MS: u64 = 15_000;
const LONGEST_RETRY_MS: u64 = 15 * 60_000;
/// Lectures sans réponse avant de dire que les appareils ne répondent plus.
const FAILURES: u32 = 3;
/// Demandes à la fois. L'hôte en permet quatre.
const AT_ONCE: usize = 3;
const MAX_DEVICES: usize = 200;
const MAX_ICE: usize = 8;
/// Les caméras qui dorment pour épargner leurs piles. Celles-ci se réveillent par
/// [`WAKE`], et rejoignent la connexion 10 à 20 secondes plus tard.
const SLEEPERS: [&str; 1] = ["AN_RSCW"];
const WAKE: &str = "https://devicemgmt-service-beta.wyze.com/device-management/api/action/run_action";
/// Ce qui est dit à une caméra avant qu'elle écoute est perdu : elle est appelée de
/// nouveau jusqu'à sa réponse.
const AGAIN_MS: u64 = 4_000;
const CALLS: u8 = 15;
/// Une offre et ses chemins. Un navigateur en propose une dizaine.
const MAX_SAID: usize = 64;

/// La valeur qui dit si une prise est allumée, et celle qui dit si elle répond.
const POWER: &str = "P3";
const PRESENT: &str = "P5";
const SUCCESS: &str = "1";
const OFFLINE: &str = "3019";

const UNREACHABLE: &str = "Wyze ne répond pas";

/// Ce qu'une demande au service attend en retour.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Call {
    /// Les appareils du compte.
    List,
    /// Les valeurs d'une prise.
    Plug(String),
    /// Une commande de la maison.
    Order(u64),
    /// Le réveil d'une caméra, pour une personne qui veut la voir.
    Wake(u64),
    /// L'image d'une caméra, pour une personne qui la regarde.
    Live(u64),
}

/// Une demande au service, toujours en JSON et en POST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// L'adresse complète.
    pub url: String,
    /// Les en-têtes.
    pub headers: Vec<(String, String)>,
    /// Le contenu.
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

/// Un serveur qui aide deux machines à se joindre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IceServer {
    /// Son adresse, comme `stun:` ou `turn:`.
    pub url: String,
    /// Le nom à lui donner, ou rien.
    pub username: String,
    /// Le mot de passe de ce nom, ou rien.
    pub credential: String,
}

/// Où rencontrer une caméra.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stream {
    /// La connexion où s'échangent l'offre et la réponse.
    url: String,
    /// De quoi la joindre ensuite directement.
    servers: Vec<IceServer>,
}

/// Ce qu'il faut faire après un évènement, dans cet ordre.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// La liste complète des appareils, puis celle des caméras parmi eux.
    Devices(Vec<Device>, Vec<DeviceId>),
    /// La valeur d'un appareil. Elle confirme peut-être une commande.
    State(DeviceId, State),
    /// L'appareil est joignable, ou non.
    Available(DeviceId, bool),
    /// Envoie une demande.
    Fetch(Call, Request),
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande n'est pas partie, ou le service l'a refusée.
    Failed(u64, String),
    /// Ouvre la connexion où la caméra attend cette personne.
    Connect(u64, String),
    /// Envoie un message sur cette connexion.
    Say(u64, String),
    /// Ferme cette connexion.
    Hang(u64),
    /// La caméra attend l'offre de cette personne, avec ces serveurs.
    Ready(u64, Vec<IceServer>),
    /// La caméra lui dit cela.
    Tell(u64, Signal),
    /// L'image demandée ne viendra pas, et pourquoi.
    Blind(u64, String),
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

struct Known {
    listed: Listed,
    told: Option<bool>,
    available: Option<bool>,
    /// La prochaine lecture, pour une prise.
    poll_ms: u64,
    polling: bool,
    failures: u32,
    /// La valeur attendue, et jusqu'à quand une autre est ignorée.
    expected: Option<(bool, u64)>,
}

impl Known {
    fn new(listed: Listed) -> Self {
        Self { listed, told: None, available: None, poll_ms: 0, polling: false, failures: 0, expected: None }
    }

    fn available(&mut self, online: bool, out: &mut Vec<Output>) {
        if self.available != Some(online)
            && let Some(id) = self.listed.id()
        {
            self.available = Some(online);
            out.push(Output::Available(id, online));
        }
    }
}

/// Où en est une personne qui regarde une caméra.
#[derive(Default)]
struct Viewer {
    /// À lui donner une fois la connexion ouverte.
    servers: Vec<IceServer>,
    /// La connexion a été demandée.
    met: bool,
    /// La caméra a répondu : l'image se passe ensuite de la connexion.
    answered: bool,
    /// L'offre du navigateur et ses chemins, à redire.
    said: Vec<String>,
    /// Le navigateur ne fait que recevoir.
    receives: bool,
    /// Le prochain appel, et combien ont été faits.
    again_ms: Option<u64>,
    calls: u8,
}

/// Ce qu'une personne attend, avec son numéro.
enum Wanted {
    Power { order: u64, mac: String, on: bool },
    Live { viewer: u64, mac: String, awake: bool },
}

#[derive(Serialize, Deserialize)]
struct Memory {
    devices: Vec<Listed>,
}

/// Suit un compte Wyze.
pub struct Controller {
    /// Le compte est à relier de nouveau. L'hôte relance alors l'extension.
    expired: bool,
    devices: BTreeMap<String, Known>,
    /// La dernière liste donnée à la maison.
    offered: Option<Vec<Device>>,
    listing: bool,
    listed: bool,
    list_ms: u64,
    retry_ms: u64,
    failures: u32,
    wanted: VecDeque<Wanted>,
    flying: BTreeMap<Call, Option<(String, bool)>>,
    /// Les personnes qui regardent une caméra.
    viewers: BTreeMap<u64, Viewer>,
    trouble: Option<String>,
    /// Ce que le compte a de plus, déjà écrit dans le journal.
    others: Vec<String>,
    /// La dernière liaison montrée.
    linked: Option<Link>,
}

impl Controller {
    /// Reprend les appareils déjà connus.
    pub fn new(saved: &[u8]) -> Self {
        let devices = serde_json::from_slice(saved).map_or_else(|_| Vec::new(), |Memory { devices }| devices);
        let known = |listed: Listed| (listed.mac.clone(), Known::new(listed));
        Self {
            expired: false,
            devices: devices.into_iter().take(MAX_DEVICES).map(known).collect(),
            offered: None,
            listing: false,
            listed: false,
            list_ms: 0,
            retry_ms: FIRST_RETRY_MS,
            failures: 0,
            wanted: VecDeque::new(),
            flying: BTreeMap::new(),
            viewers: BTreeMap::new(),
            trouble: None,
            others: Vec::new(),
            linked: None,
        }
    }

    /// Ce qui doit survivre à un redémarrage : les appareils restent connus sans Internet.
    pub fn saved(&self) -> Vec<u8> {
        let devices = self.devices.values().map(|known| known.listed.clone()).collect();
        serde_json::to_vec(&Memory { devices }).unwrap_or_default()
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
        let reason = || "le compte Wyze est à relier de nouveau".to_owned();
        for wanted in self.wanted.drain(..) {
            if let Wanted::Power { order, .. } = wanted {
                out.push(Output::Failed(order, reason()));
            }
        }
        for call in std::mem::take(&mut self.flying).into_keys() {
            if let Call::Order(order) = call {
                out.push(Output::Failed(order, reason()));
            }
        }
        // Une image déjà en route n'a plus besoin du compte.
        for (viewer, _) in self.viewers.extract_if(.., |_, known| !known.met) {
            out.push(Output::Blind(viewer, reason()));
        }
        self.offer(&mut out);
        self.lose_everyone(&mut out);
        out
    }

    /// Une commande de la maison.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let plug = |known: &&Known| known.listed.kind == Kind::Plug;
        let known = self.devices.get(device.as_str()).filter(plug);
        let (Some(known), Command::SetPower(on), false) = (known, command, self.expired) else {
            let reason = if self.expired {
                "le compte Wyze est à relier de nouveau"
            } else {
                "cet appareil n'est plus dans le compte Wyze"
            };
            return vec![Output::Failed(order, reason.into())];
        };
        self.wanted.push_back(Wanted::Power { order, mac: known.listed.mac.clone(), on });
        self.timer(now_ms)
    }

    /// Une personne veut voir une caméra.
    pub fn watch(&mut self, viewer: u64, device: &str, now_ms: u64) -> Vec<Output> {
        let known = self.devices.get(device).filter(|known| known.listed.kind == Kind::Camera);
        let reason = match known {
            _ if self.expired => "le compte Wyze est à relier de nouveau",
            None => "cette caméra n'est plus dans le compte Wyze",
            Some(known) => {
                self.wanted.push_back(Wanted::Live { viewer, mac: known.listed.mac.clone(), awake: false });
                self.viewers.insert(viewer, Viewer::default());
                return self.timer(now_ms);
            }
        };
        vec![Output::Blind(viewer, reason.into())]
    }

    /// La personne est partie.
    pub fn leave(&mut self, viewer: u64) -> Vec<Output> {
        self.wanted.retain(|wanted| !matches!(wanted, Wanted::Live { viewer: known, .. } if *known == viewer));
        let met = self.viewers.remove(&viewer).is_some_and(|viewer| viewer.met);
        if met { vec![Output::Hang(viewer)] } else { Vec::new() }
    }

    /// La connexion d'une personne est ouverte.
    pub fn opened(&mut self, viewer: u64) -> Vec<Output> {
        let servers = self.viewers.get_mut(&viewer).map(|known| std::mem::take(&mut known.servers));
        servers.map(|servers| Output::Ready(viewer, servers)).into_iter().collect()
    }

    /// Un message de la caméra à cette personne.
    pub fn received(&mut self, viewer: u64, text: &str) -> Vec<Output> {
        let Some((known, signal)) = self.viewers.get_mut(&viewer).zip(signal::read(text)) else { return Vec::new() };
        let signal = match signal {
            // Appelée plusieurs fois, elle répond parfois plusieurs fois : la première compte.
            Signal::Answer(_) if known.answered => return Vec::new(),
            Signal::Answer(sdp) => {
                (known.answered, known.again_ms) = (true, None);
                known.said.clear();
                Signal::Answer(if known.receives { signal::only_sends(&sdp) } else { sdp })
            }
            other => other,
        };
        vec![Output::Tell(viewer, signal)]
    }

    /// Un message de cette personne à la caméra.
    pub fn say(&mut self, viewer: u64, signal: Signal, now_ms: u64) -> Vec<Output> {
        let Some(known) = self.viewers.get_mut(&viewer) else { return Vec::new() };
        let signal = match signal {
            Signal::Offer(sdp) => {
                known.said.clear();
                known.receives = signal::only_receives(&sdp);
                (known.again_ms, known.calls) = (Some(now_ms.saturating_add(AGAIN_MS)), 1);
                Signal::Offer(signal::playable(&sdp))
            }
            other => other,
        };
        let Some(text) = signal::written(&signal) else { return Vec::new() };
        if !known.answered && known.said.len() < MAX_SAID {
            known.said.push(text.clone());
        }
        vec![Output::Say(viewer, text)]
    }

    /// Appelle de nouveau les caméras qui n'ont pas répondu.
    fn call_again(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        for (viewer, known) in &mut self.viewers {
            if known.again_ms.is_some_and(|at_ms| now_ms >= at_ms) {
                out.extend(known.said.iter().map(|text| Output::Say(*viewer, text.clone())));
                known.calls += 1;
                known.again_ms = (known.calls < CALLS).then(|| now_ms.saturating_add(AGAIN_MS));
            }
        }
    }

    /// La connexion d'une personne ne s'est pas ouverte, ou s'est coupée.
    pub fn closed(&mut self, viewer: u64) -> Vec<Output> {
        match self.viewers.remove(&viewer) {
            Some(Viewer { answered: false, .. }) => vec![Output::Blind(viewer, "la caméra ne répond pas".into())],
            _ => Vec::new(),
        }
    }

    /// Du temps a passé.
    pub fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        self.call_again(now_ms, &mut out);
        self.advance(now_ms, &mut out);
        out
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> Option<u64> {
        let again = self.viewers.values().filter_map(|known| known.again_ms).min();
        // Une demande en cours réveille aussi en revenant.
        if self.expired || self.flying.len() >= AT_ONCE {
            return again;
        }
        let list = (!self.listing).then_some(self.list_ms);
        let plugs = self.plugs().filter(|plug| !plug.polling).map(|plug| plug.poll_ms);
        again.into_iter().chain(list).chain(plugs).min()
    }

    /// Les prises à lire, une fois la liste venue.
    fn plugs(&self) -> impl Iterator<Item = &Known> {
        self.devices.values().filter(|known| self.listed && known.listed.kind == Kind::Plug)
    }

    /// La réponse à une demande.
    pub fn answered(&mut self, call: &Call, reply: Result<Reply, Lost>, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let Some(asked) = self.flying.remove(call) else { return out };
        let answer = understand(reply);
        match call {
            Call::List => self.list(answer, now_ms, &mut out),
            Call::Plug(mac) => self.plug(mac, answer, now_ms, &mut out),
            Call::Order(order) => match answer {
                Ok(_) => {
                    if let Some((mac, on)) = asked
                        && let Some(known) = self.devices.get_mut(&mac)
                    {
                        known.expected = Some((on, now_ms.saturating_add(HOLD_MS)));
                        known.poll_ms = now_ms.saturating_add(SOON_MS);
                        out.push(Output::Sent(*order, State::Power(on)));
                    } else {
                        out.push(Output::Failed(*order, "cet appareil n'est plus dans le compte Wyze".into()));
                    }
                }
                Err(problem) => out.push(Output::Failed(*order, problem.reason("la commande"))),
            },
            Call::Wake(viewer) => {
                // Sans ce réveil, elle est peut-être déjà debout : sa réponse le dira.
                if let Err(problem) = answer {
                    out.push(Output::Warning(problem.reason("le réveil de la caméra")));
                }
                if let Some((mac, awake)) = asked
                    && self.viewers.contains_key(viewer)
                {
                    self.wanted.push_front(Wanted::Live { viewer: *viewer, mac, awake });
                }
            }
            Call::Live(viewer) => {
                let found = answer
                    .map_err(|problem| problem.reason("la caméra"))
                    .and_then(|data| stream(&data, asked.is_some()));
                match (self.viewers.get_mut(viewer), found) {
                    // Partie avant la réponse.
                    (None, _) => {}
                    (Some(known), Ok(Stream { url, servers })) => {
                        (known.met, known.servers) = (true, servers);
                        out.push(Output::Connect(*viewer, url));
                    }
                    (Some(_), Err(reason)) => {
                        self.viewers.remove(viewer);
                        out.push(Output::Blind(*viewer, reason));
                    }
                }
            }
        }
        self.advance(now_ms, &mut out);
        out
    }

    /// Fait tout ce qui est dû : d'abord ce qu'une personne attend.
    fn advance(&mut self, now_ms: u64, out: &mut Vec<Output>) {
        if self.expired {
            return;
        }
        while self.flying.len() < AT_ONCE
            && let Some(wanted) = self.wanted.pop_front()
        {
            match wanted {
                Wanted::Power { order, mac, on } => match self.devices.get(&mac) {
                    Some(known) => {
                        let value = if on { "1" } else { "0" };
                        let request =
                            app("device/set_property", &known.listed, &json!({"pid": POWER, "pvalue": value}), now_ms);
                        self.flying.insert(Call::Order(order), Some((mac, on)));
                        out.push(Output::Fetch(Call::Order(order), request));
                    }
                    None => {
                        out.push(Output::Failed(order, "cet appareil n'est plus dans le compte Wyze".into()));
                    }
                },
                Wanted::Live { viewer, mac, awake } => match self.devices.get(&mac) {
                    Some(known) if !awake && SLEEPERS.contains(&known.listed.model.as_str()) => {
                        let request = wake(&known.listed, now_ms);
                        self.flying.insert(Call::Wake(viewer), Some((mac, true)));
                        out.push(Output::Fetch(Call::Wake(viewer), request));
                    }
                    Some(known) => {
                        self.flying.insert(Call::Live(viewer), awake.then_some((mac, true)));
                        out.push(Output::Fetch(Call::Live(viewer), live(&known.listed, now_ms)));
                    }
                    None => {
                        self.viewers.remove(&viewer);
                        out.push(Output::Blind(viewer, "cette caméra n'est plus dans le compte Wyze".into()));
                    }
                },
            }
        }
        if self.flying.len() < AT_ONCE && !self.listing && now_ms >= self.list_ms {
            self.listing = true;
            self.flying.insert(Call::List, None);
            out.push(Output::Fetch(Call::List, post("home_page/get_object_list", &json!({}), now_ms)));
        }
        if !self.listed {
            return;
        }
        for (mac, known) in &mut self.devices {
            // Une place reste libre pour une personne.
            if self.flying.len() + 1 >= AT_ONCE {
                break;
            }
            if known.listed.kind == Kind::Plug && !known.polling && now_ms >= known.poll_ms {
                known.polling = true;
                let call = Call::Plug(mac.clone());
                self.flying.insert(call.clone(), None);
                let request = app("device/get_property_list", &known.listed, &json!({"target_pid_list": []}), now_ms);
                out.push(Output::Fetch(call, request));
            }
        }
    }

    fn list(&mut self, answer: Result<Value, Problem>, now_ms: u64, out: &mut Vec<Output>) {
        self.listing = false;
        let found = answer.and_then(|data| read(&data).ok_or(Problem::Unreadable));
        let (found, others) = match found {
            Ok(found) => found,
            Err(problem) => {
                let reason = problem.reason("la liste des appareils");
                if self.trouble.as_ref() != Some(&reason) {
                    out.push(Output::Warning(reason.clone()));
                }
                self.trouble = Some(reason);
                self.failures += 1;
                self.list_ms = now_ms.saturating_add(self.retry_ms);
                self.retry_ms = (self.retry_ms * 2).min(LONGEST_RETRY_MS);
                if !self.listed || self.failures >= FAILURES {
                    self.lose_everyone(out);
                }
                return;
            }
        };
        (self.trouble, self.failures, self.retry_ms) = (None, 0, FIRST_RETRY_MS);
        self.list_ms = now_ms.saturating_add(LIST_MS);
        self.listed = true;
        if !others.is_empty() && others != self.others {
            out.push(Output::Warning(format!("appareils Wyze pas encore suivis : {}", others.join(", "))));
            self.others = others;
        }
        let before: Vec<_> = self.devices.values().map(|known| known.listed.clone()).collect();
        let mut old = std::mem::take(&mut self.devices);
        for listed in found.into_iter().take(MAX_DEVICES) {
            let known = match old.remove(&listed.mac) {
                Some(known) => Known { listed, ..known },
                None => Known::new(listed),
            };
            self.devices.insert(known.listed.mac.clone(), known);
        }
        if !before.iter().eq(self.devices.values().map(|known| &known.listed)) {
            out.push(Output::Save);
        }
        self.offer(out);
        // Une caméra ne dit si elle répond qu'au moment de la regarder.
        for known in self.devices.values_mut().filter(|known| known.listed.kind == Kind::Camera) {
            known.available(true, out);
        }
    }

    fn plug(&mut self, mac: &str, answer: Result<Value, Problem>, now_ms: u64, out: &mut Vec<Output>) {
        let pace = PACE_MS.saturating_mul(self.devices.len().try_into().unwrap_or(u64::MAX)).max(PLUG_MS);
        let Some(known) = self.devices.get_mut(mac) else { return };
        known.polling = false;
        known.poll_ms = now_ms.saturating_add(pace);
        let data = match answer {
            Ok(data) => data,
            Err(Problem::Offline) => return known.available(false, out),
            Err(_) => {
                known.failures += 1;
                if known.failures >= FAILURES || known.available.is_none() {
                    known.available(false, out);
                }
                return;
            }
        };
        known.failures = 0;
        let value = |wanted: &str| {
            let all = data["property_list"].as_array()?;
            let found = all.iter().find(|one| one["pid"] == wanted)?;
            match &found["value"] {
                Value::String(text) => Some(text == "1" || text == "true"),
                Value::Number(number) => Some(number.as_u64() == Some(1)),
                other => other.as_bool(),
            }
        };
        known.available(value(PRESENT) != Some(false), out);
        let Some(on) = value(POWER) else { return };
        let mut confirms = false;
        if let Some((expected, until_ms)) = known.expected {
            confirms = expected == on;
            if !confirms && now_ms < until_ms {
                // Pas encore suivie : une autre lecture, bientôt.
                known.poll_ms = now_ms.saturating_add(SOON_MS);
                return;
            }
            known.expected = None;
        }
        if known.told.replace(on) != Some(on) || confirms {
            out.extend(known.listed.id().map(|id| Output::State(id, State::Power(on))));
        }
    }

    /// Donne la liste à la maison, si elle a changé.
    fn offer(&mut self, out: &mut Vec<Output>) {
        let all: Vec<_> = self.devices.values().filter_map(|known| known.listed.device()).collect();
        if self.offered.as_ref() != Some(&all) {
            let cameras = self.devices.values().filter(|known| known.listed.kind == Kind::Camera);
            out.push(Output::Devices(all.clone(), cameras.filter_map(|known| known.listed.id()).collect()));
            self.offered = Some(all);
        }
    }

    fn lose_everyone(&mut self, out: &mut Vec<Output>) {
        self.devices.values_mut().for_each(|known| known.available(false, out));
    }

    /// La liaison, si elle a changé depuis la dernière fois.
    pub fn link(&mut self) -> Option<Link> {
        let state = match &self.trouble {
            _ if self.expired => "Compte à relier de nouveau",
            Some(trouble) => trouble,
            None if self.listed => "Connectée",
            None => "Se connecte",
        };
        let trouble = self.expired || self.trouble.is_some();
        let link = Link { state: state.into(), trouble, devices: self.devices.len() };
        (self.linked.as_ref() != Some(&link)).then(|| self.linked.insert(link).clone())
    }
}

/// Ce qui empêche une réponse de servir.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    Lost(Lost),
    Status(u16),
    /// Le service a donné ce code.
    Refused(String),
    /// L'appareil ne répond pas au service.
    Offline,
    Unreadable,
}

impl Problem {
    fn reason(&self, what: &str) -> String {
        match self {
            Self::Lost(Lost::Unreachable) => UNREACHABLE.into(),
            Self::Lost(Lost::TooSlow) => "Wyze répond trop lentement".into(),
            Self::Lost(Lost::TooBig) => "Wyze répond trop longuement".into(),
            Self::Lost(Lost::Forbidden) => "Genkano refuse la demande".into(),
            Self::Status(429) => "Wyze demande de patienter : trop de demandes".into(),
            Self::Status(status) => format!("Wyze refuse {what} (statut {status})"),
            Self::Refused(code) => format!("Wyze refuse {what} (code {code})"),
            Self::Offline => "l'appareil ne répond pas à Wyze".into(),
            Self::Unreadable => format!("Wyze n'a pas donné {what}"),
        }
    }
}

/// Le contenu d'une réponse, qui porte aussi son propre code.
fn understand(reply: Result<Reply, Lost>) -> Result<Value, Problem> {
    let Reply { status, body } = reply.map_err(Problem::Lost)?;
    if !(200..300).contains(&status) {
        return Err(Problem::Status(status));
    }
    let mut answer: Value = serde_json::from_slice(&body).map_err(|_| Problem::Unreadable)?;
    let code = match &answer["code"] {
        Value::String(code) => code.clone(),
        Value::Number(code) => code.to_string(),
        _ => return Err(Problem::Unreadable),
    };
    match code.as_str() {
        SUCCESS => Ok(answer["data"].take()),
        OFFLINE => Err(Problem::Offline),
        // Il finit à l'écran : court, et sans surprise.
        _ => Err(Problem::Refused(code.chars().filter(char::is_ascii_alphanumeric).take(12).collect())),
    }
}

/// Où rencontrer la caméra, ou pourquoi elle ne se montre pas.
fn stream(data: &Value, woken: bool) -> Result<Stream, String> {
    let camera = &data[0];
    let says = |name: &str| match &camera["property"][name] {
        Value::Null => None,
        value => Some(value == 1 || value == "1" || value == true),
    };
    if says("iot-device::iot-state") == Some(false) {
        return Err("la caméra est hors ligne".into());
    }
    // Son réveil vient d'être demandé, et Wyze l'apprend plus tard.
    if !woken && says("iot-device::iot-power") == Some(false) {
        return Err("la caméra est éteinte dans l'application Wyze".into());
    }
    let params = &camera["params"];
    let url = params["signaling_url"].as_str().filter(|url| !url.is_empty());
    let Some(url) = url else { return Err("Wyze ne donne pas l'image de ce modèle de caméra".into()) };
    // L'adresse est signée telle quelle, mais Wyze la code parfois deux fois.
    let url = url.replace("%2525", "%").replace("%25", "%");
    // L'hôte écrit « https » pour une connexion chiffrée, comme pour une demande.
    let url = format!("http{}", url.strip_prefix("ws").unwrap_or(&url));
    let servers = params["ice_servers"].as_array().map(Vec::as_slice).unwrap_or_default();
    let server = |raw: &Value| {
        let text = |name: &str| raw[name].as_str().unwrap_or_default().to_owned();
        Some(IceServer {
            url: raw["url"].as_str()?.to_owned(),
            username: text("username"),
            credential: text("credential"),
        })
    };
    Ok(Stream { url, servers: servers.iter().filter_map(server).take(MAX_ICE).collect() })
}

/// Une demande de l'application, avec ce qu'elle met toujours.
fn post(path: &str, fields: &Value, now_ms: u64) -> Request {
    const SOME: &str = "wyze_developer_api";
    let mut body = json!({
        "access_token": "{{access}}", "phone_id": SOME, "app_name": "com.hualai.WyzeCam", "app_ver": SOME,
        "app_version": SOME, "sc": SOME, "sv": SOME, "phone_system_type": "1", "ts": now_ms,
    });
    if let (Value::Object(body), Value::Object(fields)) = (&mut body, fields) {
        body.extend(fields.clone());
    }
    Request { url: format!("{API}/app/v2/{path}"), headers: headers(&[]), body: body.to_string().into_bytes() }
}

/// Une demande sur un appareil.
fn app(path: &str, listed: &Listed, fields: &Value, now_ms: u64) -> Request {
    let mut all = json!({"device_mac": listed.mac, "device_model": listed.model});
    if let (Value::Object(all), Value::Object(fields)) = (&mut all, fields) {
        all.extend(fields.clone());
    }
    post(path, &all, now_ms)
}

/// Le réveil que demande la page web de Wyze avant de montrer une caméra sur piles.
fn wake(listed: &Listed, now_ms: u64) -> Request {
    let body = json!({
        "capabilities": [{
            "iid": 1, "name": "iot-device",
            "functions": [{"name": "wakeup", "in": {"wakeup-live-view": "1"}}],
        }],
        "nonce": now_ms,
        "targetInfo": {"id": listed.mac, "productModel": listed.model, "type": "DEVICE"},
        "transactionId": format!("{now_ms:032x}"),
    });
    Request {
        url: WAKE.into(),
        headers: headers(&[("authorization", "{{access}}")]),
        body: body.to_string().into_bytes(),
    }
}

/// La demande que fait la page web de Wyze pour montrer une caméra.
fn live(listed: &Listed, now_ms: u64) -> Request {
    let camera = json!({
        "device_id": listed.mac, "device_model": listed.model, "provider": "webrtc",
        "parameters": {"use_trickle": true},
    });
    let body = json!({"device_list": [camera], "nonce": now_ms.to_string()});
    let id = (now_ms % 100_000).to_string();
    let signed = [
        ("appId", "strv_e7f78e9e7738dc50"),
        ("appInfo", "wyze_web_2.3.1"),
        ("access_token", "{{access}}"),
        ("Authorization", "{{access}}"),
        ("signature2", "{{signature}}"),
        ("requestid", &id),
    ];
    Request {
        url: format!("{API}/app/v4/camera/get-streams"),
        headers: headers(&signed),
        body: body.to_string().into_bytes(),
    }
}

fn headers(more: &[(&str, &str)]) -> Vec<(String, String)> {
    let json = [("Content-Type", "application/json; charset=utf-8")];
    json.iter().chain(more).map(|&(name, value)| (name.into(), value.into())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(data: Value) -> Result<Reply, Lost> {
        Ok(Reply { status: 200, body: json!({"code": "1", "data": data}).to_string().into_bytes() })
    }

    fn coded(code: &str) -> Result<Reply, Lost> {
        Ok(Reply { status: 200, body: json!({"code": code, "data": {}}).to_string().into_bytes() })
    }

    fn list() -> Result<Reply, Lost> {
        good(json!({"device_list": [
            {"mac": "P", "product_model": "WLPPO-SUB", "product_type": "OutdoorPlug", "nickname": "Guirlande"},
            {"mac": "C", "product_model": "HL_CAM4", "product_type": "Camera", "nickname": "Entrée"},
        ]}))
    }

    fn power(on: &str) -> Result<Reply, Lost> {
        good(json!({"property_list": [{"pid": "P3", "value": on}, {"pid": "P5", "value": "1"}]}))
    }

    fn camera(state: u8, power: u8, url: &str) -> Result<Reply, Lost> {
        good(json!([{"property": {"iot-device::iot-state": state, "iot-device::iot-power": power},
            "params": {"signaling_url": url, "auth_token": "", "ice_servers":
                [{"url": "turn:a:443", "username": "u", "credential": "c"}, {"url": "stun:b:443"}]}}]))
    }

    fn calls(out: &[Output]) -> Vec<Call> {
        let call = |one: &Output| if let Output::Fetch(call, _) = one { Some(call.clone()) } else { None };
        out.iter().filter_map(call).collect()
    }

    fn id(text: &str) -> DeviceId {
        DeviceId::new(text).unwrap()
    }

    fn plug() -> Call {
        Call::Plug("P".into())
    }

    /// Un compte dont la prise est éteinte.
    fn ready() -> Controller {
        let mut wyze = Controller::new(b"");
        assert_eq!(calls(&wyze.start(0)), [Call::List]);
        let out = wyze.answered(&Call::List, list(), 0);
        assert!(matches!(&out[1], Output::Devices(all, cameras) if all.len() == 2 && cameras == &[id("C")]), "{out:?}");
        assert!(out.contains(&Output::Save) && out.contains(&Output::Available(id("C"), true)));
        assert_eq!(calls(&out), [plug()]);
        let out = wyze.answered(&plug(), power("0"), 0);
        assert_eq!(out, [Output::Available(id("P"), true), Output::State(id("P"), State::Power(false))]);
        wyze
    }

    #[test]
    fn a_plug_is_driven_then_confirmed() {
        let mut wyze = ready();
        assert_eq!(wyze.wake_ms(), Some(PLUG_MS));
        let out = wyze.command(7, &id("P"), Command::SetPower(true), 1_000);
        let [Output::Fetch(Call::Order(7), request)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!(request.url, "https://app.wyzecam.com/app/v2/device/set_property");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!((&body["pid"], &body["pvalue"], &body["device_mac"]), (&json!("P3"), &json!("1"), &json!("P")));
        assert_eq!(body["access_token"], "{{access}}");
        assert_eq!(wyze.answered(&Call::Order(7), good(Value::Null), 1_200), [Output::Sent(7, State::Power(true))]);
        // L'ancienne valeur n'est pas une réponse, et se relit bientôt.
        assert_eq!(calls(&wyze.timer(3_700)), [plug()]);
        assert_eq!(wyze.answered(&plug(), power("0"), 3_800), []);
        assert_eq!(calls(&wyze.timer(6_300)), [plug()]);
        assert_eq!(wyze.answered(&plug(), power("1"), 6_400), [Output::State(id("P"), State::Power(true))]);
        assert_eq!(wyze.wake_ms(), Some(6_400 + PLUG_MS));
    }

    #[test]
    fn a_plug_that_never_follows_tells_its_real_value() {
        let mut wyze = ready();
        wyze.command(7, &id("P"), Command::SetPower(true), 0);
        wyze.answered(&Call::Order(7), good(Value::Null), 0);
        wyze.timer(HOLD_MS);
        assert_eq!(wyze.answered(&plug(), power("0"), HOLD_MS), []);
        assert_eq!(wyze.wake_ms(), Some(HOLD_MS + PLUG_MS));
    }

    #[test]
    fn a_refusal_says_why() {
        let mut wyze = ready();
        for (code, expected) in
            [("3019", "l'appareil ne répond pas à Wyze"), ("<b>9", "Wyze refuse la commande (code b9)")]
        {
            wyze.command(1, &id("P"), Command::SetPower(true), 0);
            assert_eq!(wyze.answered(&Call::Order(1), coded(code), 0), [Output::Failed(1, expected.into())]);
        }
        // Une caméra ne se commande pas, et une prise ne se regarde pas.
        assert!(matches!(wyze.command(2, &id("C"), Command::SetPower(false), 0)[..], [Output::Failed(2, _)]));
        assert!(matches!(wyze.watch(3, "P", 0)[..], [Output::Blind(3, _)]));
    }

    #[test]
    fn a_camera_is_shown() {
        let mut wyze = ready();
        let out = wyze.watch(4, "C", 1_700_000_012_345);
        let Some(Output::Fetch(Call::Live(4), request)) = out.first() else { panic!("{out:?}") };
        assert!(request.headers.contains(&("signature2".into(), "{{signature}}".into())));
        assert!(request.headers.contains(&("requestid".into(), "12345".into())));
        let url = "wss://m-1.kinesisvideo.us-west-2.amazonaws.com/?X-Amz-ChannelARN=arn%253Aaws&X-Amz-Signature=a";
        let out = wyze.answered(&Call::Live(4), camera(1, 1, url), 0);
        let [Output::Connect(4, met)] = out.as_slice() else { panic!("{out:?}") };
        assert!(met.starts_with("https://m-1.") && met.contains("arn%3Aaws"), "{met}");
        let out = wyze.opened(4);
        let [Output::Ready(4, servers)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!((servers.len(), servers[0].username.as_str()), (2, "u"));
        assert!(matches!(wyze.say(4, Signal::Offer("v=0".into()), 0)[..], [Output::Say(4, _)]));
        // « {"sdp":"a"} » en base64.
        let text = r#"{"messageType":"SDP_ANSWER","messagePayload":"eyJzZHAiOiJhIn0="}"#;
        assert_eq!(wyze.received(4, text), [Output::Tell(4, Signal::Answer("a".into()))]);
        // Après la réponse, la connexion ne sert plus à l'image.
        assert_eq!(wyze.closed(4), []);
        // Une personne partie à temps ne laisse rien derrière elle.
        wyze.watch(6, "C", 0);
        assert_eq!(wyze.leave(6), []);
        assert_eq!(wyze.answered(&Call::Live(6), camera(1, 1, url), 0), []);
        for (viewer, leaves) in [(7, true), (8, false)] {
            wyze.watch(viewer, "C", 0);
            wyze.answered(&Call::Live(viewer), camera(1, 1, url), 0);
            let silent = Output::Blind(viewer, "la caméra ne répond pas".into());
            let (out, expected) =
                if leaves { (wyze.leave(viewer), Output::Hang(viewer)) } else { (wyze.closed(viewer), silent) };
            assert_eq!(out, [expected]);
        }
        for (answer, expected) in [
            (camera(0, 1, url), "la caméra est hors ligne"),
            (camera(1, 0, url), "la caméra est éteinte dans l'application Wyze"),
            (camera(1, 1, ""), "Wyze ne donne pas l'image de ce modèle de caméra"),
            (Err(Lost::Unreachable), UNREACHABLE),
        ] {
            wyze.watch(5, "C", 0);
            assert_eq!(wyze.answered(&Call::Live(5), answer, 0), [Output::Blind(5, expected.into())]);
        }
    }

    #[test]
    fn devices_survive_a_breakdown() {
        let mut wyze = ready();
        let mut again = Controller::new(&wyze.saved());
        let out = again.start(0);
        assert!(matches!(&out[0], Output::Devices(all, _) if all.len() == 2), "{out:?}");
        let out = again.answered(&Call::List, Err(Lost::Unreachable), 0);
        assert!(out.contains(&Output::Available(id("P"), false)) && out.contains(&Output::Available(id("C"), false)));
        assert_eq!(again.wake_ms(), Some(FIRST_RETRY_MS));
        assert_eq!(again.link().unwrap(), Link { state: UNREACHABLE.into(), trouble: true, devices: 2 });
        assert_eq!(again.link(), None);

        // Une seule lecture manquée ne veut rien dire.
        for (at, lost) in [(1, false), (2, false), (3, true)] {
            wyze.timer(at * PLUG_MS);
            let out = wyze.answered(&plug(), Err(Lost::TooSlow), at * PLUG_MS);
            assert_eq!(out.contains(&Output::Available(id("P"), false)), lost, "{at}");
        }
    }

    #[test]
    fn an_expired_account_answers_everyone() {
        let mut wyze = ready();
        wyze.command(1, &id("P"), Command::SetPower(true), 0);
        wyze.watch(2, "C", 0);
        let out = wyze.expired();
        assert!(out.iter().any(|one| matches!(one, Output::Failed(1, _))));
        assert!(out.iter().any(|one| matches!(one, Output::Blind(2, _))));
        assert!(out.contains(&Output::Available(id("P"), false)));
        assert_eq!(wyze.wake_ms(), None);
        assert!(matches!(wyze.command(3, &id("P"), Command::SetPower(true), 0)[..], [Output::Failed(3, _)]));
        assert!(wyze.link().unwrap().trouble);
    }

    #[test]
    fn a_sleeping_camera_is_woken_then_called_until_it_answers() {
        let mut wyze = Controller::new(&[]);
        wyze.start(0);
        let list = json!({"device_list": [
            {"mac": "S", "product_model": "AN_RSCW", "product_type": "Camera", "nickname": "Cour"}]});
        wyze.answered(&Call::List, good(list), 0);
        let out = wyze.watch(1, "S", 0);
        let [Output::Fetch(Call::Wake(1), request)] = out.as_slice() else { panic!("{out:?}") };
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["targetInfo"]["productModel"], "AN_RSCW");
        // Un réveil refusé n'empêche pas d'essayer.
        let out = wyze.answered(&Call::Wake(1), Err(Lost::TooSlow), 0);
        let [Output::Warning(_), Output::Fetch(Call::Live(1), _)] = out.as_slice() else { panic!("{out:?}") };
        let url = "wss://m-1.kinesisvideo.us-west-2.amazonaws.com/?a=b";
        // Wyze la croit encore éteinte.
        let out = wyze.answered(&Call::Live(1), camera(1, 0, url), 0);
        assert!(matches!(out[..], [Output::Connect(1, _)]), "{out:?}");
        wyze.opened(1);
        wyze.say(1, Signal::Offer("a=recvonly\r\n".into()), 1_000);
        let path = crate::Candidate { candidate: "c".into(), mid: None, line: None };
        wyze.say(1, Signal::Candidate(path), 1_100);
        assert_eq!(wyze.wake_ms(), Some(5_000));
        assert_eq!(wyze.timer(4_999), []);
        assert!(matches!(wyze.timer(5_000)[..], [Output::Say(1, _), Output::Say(1, _)]));
        assert_eq!(wyze.wake_ms(), Some(9_000));
        // « {"sdp":"a=sendrecv"} » en base64.
        let text = r#"{"messageType":"SDP_ANSWER","messagePayload":"eyJzZHAiOiJhPXNlbmRyZWN2In0="}"#;
        assert_eq!(wyze.received(1, text), [Output::Tell(1, Signal::Answer("a=sendonly".into()))]);
        assert_eq!(wyze.received(1, text), []);
        assert_eq!(wyze.timer(9_000), []);
        // Une personne partie pendant le réveil ne demande plus rien.
        wyze.watch(2, "S", 9_000);
        wyze.leave(2);
        assert_eq!(wyze.answered(&Call::Wake(2), good(json!({})), 9_000), []);
    }
}
