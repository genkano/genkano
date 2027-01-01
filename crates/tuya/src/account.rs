//! Le compte : la connexion par code QR, la session et la connexion ouverte. Le
//! contrôleur des appareils ne voit que des demandes et des réponses en clair.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use genkano_link::mqtt::{self, Heard, Hello, Talk};
use genkano_model::{Command, DeviceId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::controller::{self, Call, Controller, Link, Lost, Method, Output, Reply};
use crate::seal::{Seal, Session, hex, random};
use crate::{API, CLIENT, DOMAINS, SCHEMA};

const LOGIN: &str = "/v1.0/m/life/home-assistant/qrcode/tokens";
/// Ce que l'application reconnaît dans le code QR.
const SCANNED: &str = "tuyaSmart--qrLogin?token=";
/// Le nom du champ que la personne remplit.
pub const USER_CODE: &str = "user_code";
const MAX_USER_CODE: usize = 32;
/// Entre deux questions, pendant que la personne balaie le code.
const SCAN_MS: u64 = 3_000;
const SCAN_PATIENCE_MS: u64 = 5 * 60_000;
/// Une session presque finie est remplacée avant de servir.
const MARGIN_MS: u64 = 60_000;
/// Après un renouvellement sans réponse, l'attente avant le suivant.
const RENEW_RETRY_MS: u64 = 15_000;
const ALIVE_S: u16 = 60;
/// Le temps d'ouvrir la connexion.
const OPENING_MS: u64 = 30_000;
/// La connexion ouverte se renouvelle un peu avant la fin de son accès.
const SHORTEST_MS: u64 = 5 * 60_000;
const LONGEST_MS: u64 = 24 * 60 * 60_000;

const WRONG_CODE: &str =
    "Ce code n'est pas reconnu. Recopie celui que montre l'application, ou demandes-y un nouveau code.";
const NO_ANSWER: &str = "Tuya ne répond pas. Vérifie la connexion à Internet, ou réessaie plus tard.";
const TOO_LATE: &str = "Personne n'a balayé le code à temps. Recommence du début.";

/// Une demande prête à partir. Elle peut porter un jeton.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// Elle envoie quelque chose, au lieu de lire.
    pub post: bool,
    /// L'adresse complète.
    pub url: String,
    /// Les en-têtes.
    pub headers: Vec<(String, String)>,
    /// Le contenu, en JSON.
    pub body: Vec<u8>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Request(…)")
    }
}

/// Ce que la personne voit pendant qu'elle relie son compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Un code QR à balayer, qui porte ce texte.
    Scan(String),
    /// Le compte est relié.
    Done,
    /// Il ne l'est pas, et pourquoi.
    Failed(String),
}

/// Ce qu'il faut faire après un évènement, dans cet ordre.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Envoie une demande sous ce numéro.
    Fetch(u64, Request),
    /// Ouvre une connexion chiffrée vers un serveur.
    Open {
        /// Son nom.
        host: String,
        /// Son port.
        port: u16,
        /// Une autorité de plus que les publiques, en DER. Seul un essai en donne une.
        authority: Option<Vec<u8>>,
    },
    /// Envoie ces octets sur la connexion.
    Send(Vec<u8>),
    /// Ferme la connexion.
    Close,
    /// L'étape suivante pour la personne qui relie le compte.
    Step(Step),
    /// Le compte est à relier de nouveau.
    Expired,
    /// Ce que rend [`Account::saved`] a changé.
    Save,
    /// Ce qui concerne la maison.
    House(Output),
}

/// Ce qui survit à un redémarrage.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    session: Option<Session>,
    /// Le service ne veut plus de cette session.
    expired: bool,
    devices: Value,
}

/// À qui va la réponse d'une demande chiffrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Renew,
    /// L'accès aux messages.
    Live,
    Call(Call),
}

/// Une demande en clair, et ce qu'elle attend.
#[derive(Clone)]
struct Plain {
    purpose: Purpose,
    request: controller::Request,
    /// Elle a déjà été refusée une fois.
    again: bool,
}

enum Asked {
    Code { user: String },
    Scan,
    Sealed { seal: Box<Seal>, refresh: String, plain: Plain },
}

/// Une personne relie le compte.
struct Linking {
    user: String,
    /// Le texte du code QR, une fois donné.
    token: Option<String>,
    /// La prochaine question, ou rien pendant qu'une autre attend.
    at_ms: Option<u64>,
    until_ms: u64,
}

/// L'accès aux messages du service.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Access {
    url: String,
    client_id: String,
    username: String,
    password: String,
    /// En secondes.
    #[serde(default)]
    expire_time: u64,
    topic: Topics,
    /// L'autorité d'un service simulé, en base 64.
    #[cfg(feature = "simulated")]
    authority: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Topics {
    owner_id: Topic,
    dev_id: Topic,
}

#[derive(Deserialize)]
struct Topic {
    sub: String,
}

/// La connexion ouverte.
struct Stream {
    access: Access,
    /// Rien tant que la connexion s'ouvre.
    talk: Option<Talk>,
    until_ms: u64,
    opening_ms: u64,
}

/// Suit un compte Smart Life ou Tuya Smart.
#[derive(Default)]
pub struct Account {
    controller: Controller,
    session: Option<Session>,
    expired: bool,
    /// Le service a refusé la session avant sa fin.
    stale: bool,
    renewing: bool,
    renew_ms: u64,
    linking: Option<Linking>,
    asked: BTreeMap<u64, Asked>,
    last: u64,
    /// Ce qui attend une session neuve.
    waiting: VecDeque<Plain>,
    stream: Option<Stream>,
}

/// Un nom fait de lettres, de chiffres et des signes d'un jeton.
fn is_plain(text: &str, other: &str) -> bool {
    !text.is_empty() && text.len() <= 256 && text.chars().all(|one| one.is_ascii_alphanumeric() || other.contains(one))
}

/// La réponse du service, en clair.
struct Answer {
    success: bool,
    whole: Value,
}

impl Answer {
    fn read(reply: &Reply) -> Option<Self> {
        let whole: Value = serde_json::from_slice(&reply.body).ok().filter(Value::is_object)?;
        Some(Self { success: whole["success"] == true, whole })
    }

    /// Le service ne reconnaît plus la session.
    fn is_about_identity(&self) -> bool {
        let code = self.whole["code"].as_str().map_or_else(|| self.whole["code"].to_string(), str::to_owned);
        let words = self.whole["msg"].as_str().unwrap_or_default().to_ascii_lowercase();
        let known = ["1004", "1010", "1011", "1012"].contains(&code.as_str())
            || ["sign invalid", "token invalid", "token is expired"].iter().any(|one| words.contains(one));
        !self.success && known
    }
}

/// Le serveur d'une région, s'il est bien à Tuya.
fn door(url: &str) -> Option<String> {
    #[cfg(feature = "simulated")]
    if url.contains("://127.0.0.1") {
        return Some(url.to_owned());
    }
    let host = url.strip_prefix("https://")?.trim_end_matches('/');
    let ours = DOMAINS.iter().any(|domain| host.strip_suffix(domain).is_some_and(|start| start.ends_with('.')));
    (ours && is_plain(host, "-.")).then(|| format!("https://{host}"))
}

impl Account {
    /// Reprend le compte et les appareils déjà connus.
    pub fn new(saved: &[u8]) -> Self {
        let Memory { session, expired, devices } = serde_json::from_slice(saved).unwrap_or_default();
        let controller = Controller::new(devices.to_string().as_bytes());
        Self { controller, session, expired, ..Self::default() }
    }

    /// Ce qui doit survivre à un redémarrage, session comprise.
    pub fn saved(&self) -> Vec<u8> {
        let devices = serde_json::from_slice(&self.controller.saved()).unwrap_or_default();
        let memory = Memory { session: self.session.clone(), expired: self.expired, devices };
        serde_json::to_vec(&memory).unwrap_or_default()
    }

    /// Commence à suivre le compte, s'il y en a un.
    pub fn start(&mut self, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.session.is_none() {
            out.push(Action::House(Output::Devices(Vec::new())));
        } else if self.expired {
            out.push(Action::Expired);
            let outputs = self.controller.expired();
            self.follow(outputs, now_ms, &mut out);
        } else {
            let outputs = self.controller.start(now_ms);
            self.follow(outputs, now_ms, &mut out);
        }
        out
    }

    /// Une personne relie un compte, avec ce que montre son application.
    pub fn link_with(&mut self, fields: &BTreeMap<String, String>, now_ms: u64) -> Vec<Action> {
        let user = fields.get(USER_CODE).map(|user| user.trim()).unwrap_or_default();
        if user.len() > MAX_USER_CODE || !is_plain(user, "") {
            return vec![Action::Step(Step::Failed(WRONG_CODE.into()))];
        }
        let until_ms = now_ms.saturating_add(SCAN_PATIENCE_MS);
        self.linking = Some(Linking { user: user.to_owned(), token: None, at_ms: None, until_ms });
        let url = format!("{API}{LOGIN}?clientid={CLIENT}&usercode={user}&schema={SCHEMA}");
        vec![self.ask(Asked::Code { user: user.to_owned() }, true, url)]
    }

    /// La personne renonce à relier le compte. Celui d'avant reste.
    pub fn cancelled(&mut self) {
        self.linking = None;
    }

    /// La personne oublie le compte.
    pub fn forgotten(&mut self) -> Vec<Action> {
        let mut out = Vec::new();
        if self.stream.is_some() {
            out.push(Action::Close);
        }
        // Une réponse encore en route n'a plus de destinataire.
        *self = Self { last: self.last, ..Self::default() };
        out.extend([Action::Save, Action::House(Output::Devices(Vec::new()))]);
        out
    }

    fn ask(&mut self, asked: Asked, post: bool, url: String) -> Action {
        self.last += 1;
        self.asked.insert(self.last, asked);
        Action::Fetch(self.last, Request { post, url, headers: Vec::new(), body: Vec::new() })
    }

    /// La réponse à une demande.
    pub fn answered(&mut self, number: u64, reply: Result<Reply, Lost>, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        match self.asked.remove(&number) {
            None => {}
            Some(Asked::Code { user }) => self.invited(&user, reply, now_ms, &mut out),
            Some(Asked::Scan) => self.scanned(reply, now_ms, &mut out),
            Some(Asked::Sealed { seal, refresh, plain }) => {
                let reply = reply.and_then(|reply| unsealed(&seal, reply));
                self.unsealed(&refresh, plain, reply, now_ms, &mut out);
            }
        }
        out
    }

    fn fail(&mut self, reason: &str, out: &mut Vec<Action>) {
        self.linking = None;
        out.push(Action::Step(Step::Failed(reason.into())));
    }

    /// Le code QR arrive, ou non.
    fn invited(&mut self, user: &str, reply: Result<Reply, Lost>, now_ms: u64, out: &mut Vec<Action>) {
        let Some(linking) = self.linking.as_mut().filter(|linking| linking.user == user) else { return };
        let Some(answer) = reply.ok().and_then(|reply| Answer::read(&reply)) else { return self.fail(NO_ANSWER, out) };
        let token = answer.whole["result"]["qrcode"].as_str();
        let Some(token) = token.filter(|token| answer.success && is_plain(token, "-_.~")) else {
            return self.fail(WRONG_CODE, out);
        };
        linking.token = Some(token.to_owned());
        linking.at_ms = Some(now_ms.saturating_add(SCAN_MS));
        out.push(Action::Step(Step::Scan(format!("{SCANNED}{token}"))));
    }

    /// La personne a donné son accord, ou pas encore.
    fn scanned(&mut self, reply: Result<Reply, Lost>, now_ms: u64, out: &mut Vec<Action>) {
        #[derive(Deserialize)]
        struct Given {
            access_token: String,
            refresh_token: String,
            expire_time: u64,
            endpoint: String,
        }
        let Some(linking) = self.linking.as_mut() else { return };
        let answer = reply.ok().and_then(|reply| Answer::read(&reply));
        // Une coupure d'un instant ne fait pas tout recommencer.
        let Some(answer) = answer.filter(|answer| answer.success) else {
            linking.at_ms = Some(now_ms.saturating_add(SCAN_MS));
            return;
        };
        let given = serde_json::from_value::<Given>(answer.whole["result"].clone());
        let Some(given) = given.ok().filter(|given| is_plain(&given.refresh_token, "-_.~")) else {
            return self.fail("Tuya a donné une réponse illisible. Recommence du début.", out);
        };
        let Some(door) = door(&given.endpoint) else {
            let host: String = given.endpoint.chars().filter(char::is_ascii_graphic).take(60).collect();
            return self.fail(&format!("Tuya range ce compte sur un serveur inconnu de Genkano ({host})."), out);
        };
        let until_ms = now_ms.saturating_add(given.expire_time.saturating_mul(1000));
        let session = Session { door, access: given.access_token, refresh: given.refresh_token, until_ms };
        if self.stream.is_some() {
            out.push(Action::Close);
        }
        *self = Self { last: self.last, session: Some(session), ..Self::default() };
        out.extend([Action::Save, Action::Step(Step::Done)]);
        out.extend(self.start(now_ms));
    }

    /// Fait une demande chiffrée, ou la garde pendant que la session se renouvelle.
    fn send(&mut self, plain: Plain, now_ms: u64, out: &mut Vec<Action>) {
        let Some(session) = self.session.clone().filter(|_| !self.expired) else {
            return self.deliver(plain, Err(Lost::Unreachable), now_ms, out);
        };
        let fresh = session.until_ms > now_ms.saturating_add(MARGIN_MS) && !self.stale;
        if fresh || plain.purpose == Purpose::Renew {
            let Some((seal, request)) = Seal::new(&session.refresh)
                .and_then(|seal| seal.request(&session, &plain.request, now_ms).map(|request| (seal, request)))
            else {
                return self.deliver(plain, Err(Lost::Forbidden), now_ms, out);
            };
            self.last += 1;
            self.asked.insert(self.last, Asked::Sealed { seal: Box::new(seal), refresh: session.refresh, plain });
            return out.push(Action::Fetch(self.last, request));
        }
        // Le service vient de ne pas répondre : inutile d'insister.
        if !self.renewing && now_ms < self.renew_ms {
            return self.deliver(plain, Err(Lost::Unreachable), now_ms, out);
        }
        self.waiting.push_back(plain);
        if !std::mem::replace(&mut self.renewing, true) {
            let url = format!("{API}/v1.0/m/token/{}", session.refresh);
            let request = controller::Request { method: Method::Get, url, body: Vec::new() };
            self.send(Plain { purpose: Purpose::Renew, request, again: false }, now_ms, out);
        }
    }

    fn unsealed(
        &mut self,
        refresh: &str,
        plain: Plain,
        reply: Result<Reply, Lost>,
        now_ms: u64,
        out: &mut Vec<Action>,
    ) {
        let answer = reply.as_ref().ok().and_then(Answer::read);
        let refused = answer.as_ref().is_some_and(Answer::is_about_identity);
        if plain.purpose == Purpose::Renew {
            return self.renewed(answer, now_ms, out);
        }
        if refused && !plain.again {
            // Refusée avant sa fin : une session neuve suffit d'habitude. Une autre
            // demande l'a peut-être déjà remplacée.
            if self.session.as_ref().is_some_and(|session| session.refresh == refresh) {
                self.stale = true;
            }
            return self.send(Plain { again: true, ..plain }, now_ms, out);
        }
        self.deliver(plain, reply, now_ms, out);
    }

    fn renewed(&mut self, answer: Option<Answer>, now_ms: u64, out: &mut Vec<Action>) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Given {
            access_token: String,
            refresh_token: String,
            expire_time: u64,
        }
        self.renewing = false;
        let waiting = std::mem::take(&mut self.waiting);
        if answer.as_ref().is_some_and(Answer::is_about_identity) {
            self.expired = true;
            out.extend([Action::Save, Action::Expired]);
            if self.stream.take().is_some() {
                out.push(Action::Close);
            }
            let outputs = self.controller.expired();
            return self.follow(outputs, now_ms, out);
        }
        let given = answer.filter(|answer| answer.success);
        let given = given.and_then(|answer| serde_json::from_value::<Given>(answer.whole["result"].clone()).ok());
        match given.filter(|given| is_plain(&given.refresh_token, "-_.~")).zip(self.session.as_mut()) {
            Some((given, session)) => {
                session.access = given.access_token;
                session.refresh = given.refresh_token;
                session.until_ms = now_ms.saturating_add(given.expire_time.saturating_mul(1000).max(2 * MARGIN_MS));
                self.stale = false;
                // La session d'avant ne vaut plus : celle-ci se garde avant de servir.
                out.push(Action::Save);
            }
            None => self.renew_ms = now_ms.saturating_add(RENEW_RETRY_MS),
        }
        for plain in waiting {
            self.send(plain, now_ms, out);
        }
    }

    /// Donne une réponse en clair à qui l'attend.
    fn deliver(&mut self, plain: Plain, reply: Result<Reply, Lost>, now_ms: u64, out: &mut Vec<Action>) {
        match plain.purpose {
            Purpose::Renew => self.renewed(None, now_ms, out),
            Purpose::Call(call) => {
                let outputs = self.controller.answered(call, reply, now_ms);
                self.follow(outputs, now_ms, out);
            }
            Purpose::Live => {
                let answer = reply.ok().and_then(|reply| Answer::read(&reply)).filter(|answer| answer.success);
                let access = answer.and_then(|answer| serde_json::from_value(answer.whole["result"].clone()).ok());
                if !access.is_some_and(|access| self.open(access, now_ms, out)) {
                    self.cut(now_ms, out);
                }
            }
        }
    }

    fn open(&mut self, access: Access, now_ms: u64, out: &mut Vec<Action>) -> bool {
        let server = access.url.strip_prefix("ssl://").and_then(|server| server.trim_end_matches('/').split_once(':'));
        let Some((host, port)) = server.and_then(|(host, port)| Some((host, port.parse().ok()?))) else { return false };
        // Le même soin que pour la région du compte.
        if door(&format!("https://{host}")).is_none() {
            out.push(Action::House(Output::Warning("Tuya donne un serveur de messages inconnu".into())));
            return false;
        }
        #[cfg(feature = "simulated")]
        let authority = base64::Engine::decode(&base64::prelude::BASE64_STANDARD, &access.authority).ok();
        #[cfg(not(feature = "simulated"))]
        let authority = None;
        out.push(Action::Open { host: host.to_owned(), port, authority });
        let time = access.expire_time.saturating_mul(1000).saturating_sub(MARGIN_MS);
        self.stream = Some(Stream {
            access,
            talk: None,
            until_ms: now_ms.saturating_add(time.clamp(SHORTEST_MS, LONGEST_MS)),
            opening_ms: now_ms.saturating_add(OPENING_MS),
        });
        true
    }

    /// Suit ce que demandent les appareils.
    fn follow(&mut self, outputs: Vec<Output>, now_ms: u64, out: &mut Vec<Action>) {
        for output in outputs {
            match output {
                Output::Fetch(call, request) => {
                    self.send(Plain { purpose: Purpose::Call(call), request, again: false }, now_ms, out);
                }
                Output::Connect(url) => {
                    let id = random::<16>().map(|id| hex(&id)).unwrap_or_default();
                    let body = json!({"linkId": format!("genkano.{id}")}).to_string().into_bytes();
                    let request = controller::Request { method: Method::Post, url, body };
                    self.send(Plain { purpose: Purpose::Live, request, again: false }, now_ms, out);
                }
                Output::Say(text) => {
                    let Some(Stream { access, talk: Some(talk), .. }) = self.stream.as_mut() else { continue };
                    let topics = access.topic.named(&text);
                    if talk.is_welcome() && !topics.is_empty() {
                        out.push(Action::Send(talk.subscribe(topics.iter().map(String::as_str), false)));
                    }
                }
                Output::Save => out.push(Action::Save),
                other => out.push(Action::House(other)),
            }
        }
    }

    /// La connexion est ouverte : se présente.
    pub fn opened(&mut self, now_ms: u64) -> Vec<Action> {
        let Some(stream) = self.stream.as_mut() else { return Vec::new() };
        let Access { client_id, username, password, .. } = &stream.access;
        let hello = Hello { client: client_id, user: username, password: Some(password), alive_s: ALIVE_S };
        let (talk, bytes) = Talk::new(&hello, now_ms);
        stream.talk = Some(talk);
        vec![Action::Send(bytes)]
    }

    /// Des octets arrivent sur la connexion.
    pub fn received(&mut self, bytes: &[u8], now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(talk) = self.stream.as_mut().and_then(|stream| stream.talk.as_mut()) else { return out };
        let Ok(all) = talk.received(bytes, now_ms) else {
            self.hang(now_ms, &mut out);
            return out;
        };
        for heard in all {
            let outputs = match heard {
                Heard::Welcome => self.controller.opened(now_ms),
                Heard::Refused => {
                    self.hang(now_ms, &mut out);
                    return out;
                }
                Heard::Message { payload, .. } => self.controller.received(&String::from_utf8_lossy(&payload), now_ms),
                Heard::Reply(bytes) => {
                    out.push(Action::Send(bytes));
                    continue;
                }
                Heard::Taken(_) => continue,
            };
            self.follow(outputs, now_ms, &mut out);
        }
        out
    }

    /// La connexion ne s'est pas ouverte, ou s'est coupée.
    pub fn closed(&mut self, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.stream.is_some() {
            self.cut(now_ms, &mut out);
        }
        out
    }

    fn hang(&mut self, now_ms: u64, out: &mut Vec<Action>) {
        out.push(Action::Close);
        self.cut(now_ms, out);
    }

    fn cut(&mut self, now_ms: u64, out: &mut Vec<Action>) {
        self.stream = None;
        let outputs = self.controller.closed(now_ms);
        self.follow(outputs, now_ms, out);
    }

    /// Une commande de la maison.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        let outputs = self.controller.command(order, device, command, now_ms);
        self.follow(outputs, now_ms, &mut out);
        out
    }

    /// Du temps a passé.
    pub fn timer(&mut self, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(Linking { user, token: Some(token), at_ms, until_ms }) = &mut self.linking {
            if now_ms >= *until_ms {
                self.fail(TOO_LATE, &mut out);
            } else if at_ms.take_if(|at| now_ms >= *at).is_some() {
                let url = format!("{API}{LOGIN}/{token}?clientid={CLIENT}&usercode={user}");
                out.push(self.ask(Asked::Scan, false, url));
            }
        }
        if let Some(stream) = &mut self.stream {
            let said = match &mut stream.talk {
                _ if now_ms >= stream.until_ms => Err(mqtt::Lost),
                Some(talk) => talk.timer(now_ms),
                None if now_ms >= stream.opening_ms => Err(mqtt::Lost),
                None => Ok(None),
            };
            match said {
                Ok(bytes) => out.extend(bytes.map(Action::Send)),
                Err(mqtt::Lost) => self.hang(now_ms, &mut out),
            }
        }
        if self.session.is_some() {
            let outputs = self.controller.timer(now_ms);
            self.follow(outputs, now_ms, &mut out);
        }
        out
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> Option<u64> {
        let scan = self.linking.as_ref().and_then(|linking| Some(linking.at_ms?.min(linking.until_ms)));
        let stream = self
            .stream
            .as_ref()
            .map(|stream| stream.talk.as_ref().map_or(stream.opening_ms, Talk::wake_ms).min(stream.until_ms));
        let devices = self.session.as_ref().and_then(|_| self.controller.wake_ms());
        [scan, stream, devices].into_iter().flatten().min()
    }

    /// Où en est la liaison, à montrer à la personne. Rend `None` si rien n'a changé.
    pub fn link(&mut self) -> Option<Link> {
        self.session.as_ref()?;
        self.controller.link()
    }
}

/// Déchiffre le résultat d'une réponse.
fn unsealed(seal: &Seal, reply: Reply) -> Result<Reply, Lost> {
    let Some(mut answer) = Answer::read(&reply) else { return Ok(reply) };
    if let Some(sealed) = answer.whole["result"].as_str().filter(|sealed| answer.success && !sealed.is_empty()) {
        answer.whole["result"] = seal.opened(sealed).ok_or(Lost::Unreachable)?;
    }
    Ok(Reply { status: reply.status, body: answer.whole.to_string().into_bytes() })
}

impl Topics {
    /// Les sujets que désigne une demande de [`crate::live`].
    fn named(&self, asked: &str) -> Vec<String> {
        let asked: Value = serde_json::from_str(asked).unwrap_or_default();
        let list = |name: &str| asked[name].as_array().cloned().unwrap_or_default();
        let homes =
            list("homes").into_iter().filter_map(|id| Some(self.owner_id.sub.replace("{ownerId}", id.as_str()?)));
        let devices = list("devices").into_iter().filter_map(|device| {
            let end = if device["points"] == true { "pen" } else { "sta" };
            Some(format!("{}/{end}", self.dev_id.sub.replace("{devId}", device["id"].as_str()?)))
        });
        homes.chain(devices).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(body: Value) -> Result<Reply, Lost> {
        Ok(Reply { status: 200, body: body.to_string().into_bytes() })
    }

    /// La demande unique de ces actions.
    fn fetched(actions: &[Action]) -> (u64, String) {
        let found = actions.iter().filter_map(|action| match action {
            Action::Fetch(number, request) => Some((*number, request.url.clone())),
            _ => None,
        });
        let found: Vec<_> = found.collect();
        assert_eq!(found.len(), 1, "{actions:?}");
        found[0].clone()
    }

    fn fields(code: &str) -> BTreeMap<String, String> {
        [(USER_CODE.to_owned(), code.to_owned())].into()
    }

    fn given(endpoint: &str) -> Value {
        json!({"success": true, "t": 1, "result": {"access_token": "court", "refresh_token": "durable",
            "expire_time": 7200, "uid": "u", "username": "moi", "endpoint": endpoint}})
    }

    /// Un compte qui vient d'être relié, et sa première demande.
    fn linked() -> (Account, u64) {
        let mut account = Account::new(&[]);
        let (number, _) = fetched(&account.link_with(&fields(" AbC1 "), 0));
        let shown = account.answered(number, reply(json!({"success": true, "result": {"qrcode": "qr"}})), 0);
        assert_eq!(shown, [Action::Step(Step::Scan("tuyaSmart--qrLogin?token=qr".into()))]);
        assert_eq!(account.wake_ms(), Some(SCAN_MS));
        let (number, url) = fetched(&account.timer(SCAN_MS));
        assert!(url.starts_with(&format!("{API}{LOGIN}/qr?clientid={CLIENT}&usercode=AbC1")));
        assert_eq!(account.answered(number, reply(json!({"success": false})), SCAN_MS), []);
        let (number, _) = fetched(&account.timer(2 * SCAN_MS));
        let actions = account.answered(number, reply(given("https://apigw.tuyaus.com")), 2 * SCAN_MS);
        assert!(actions.starts_with(&[Action::Save, Action::Step(Step::Done)]));
        let (number, url) = fetched(&actions);
        assert_eq!(url, "https://apigw.tuyaus.com/v1.0/m/life/users/homes");
        (account, number)
    }

    /// La réponse du service, chiffrée comme il le ferait.
    fn sealed(account: &Account, number: u64, result: &Value) -> Result<Reply, Lost> {
        let Some(Asked::Sealed { seal, .. }) = account.asked.get(&number) else { panic!("demande {number}") };
        reply(json!({"success": true, "t": 1, "result": seal.sealed_for_test(result)}))
    }

    #[test]
    fn a_scanned_code_links_the_account() {
        let (mut account, number) = linked();
        let homes = sealed(&account, number, &json!([{"ownerId": "77"}]));
        let actions = account.answered(number, homes, 10_000);
        assert!(actions.iter().any(|action| matches!(action, Action::Fetch(_, request)
            if request.url.starts_with("https://apigw.tuyaus.com/v1.0/m/life/ha/home/devices?encdata="))));
        // Le compte survit à un redémarrage.
        let mut again = Account::new(&account.saved());
        assert_eq!(fetched(&again.start(20_000)).1, "https://apigw.tuyaus.com/v1.0/m/life/users/homes");
        let actions = again.forgotten();
        assert_eq!(actions, [Action::Save, Action::House(Output::Devices(Vec::new()))]);
        assert!(!String::from_utf8(again.saved()).unwrap().contains("durable"));
    }

    #[test]
    fn a_refused_code_says_why() {
        let wrong = Action::Step(Step::Failed(WRONG_CODE.into()));
        let mut account = Account::new(&[]);
        for code in ["", "a&b", "trop-long-trop-long-trop-long-trop"] {
            assert_eq!(account.link_with(&fields(code), 0), std::slice::from_ref(&wrong), "{code}");
        }
        let (number, _) = fetched(&account.link_with(&fields("abc"), 0));
        assert_eq!(account.answered(number, reply(json!({"success": false})), 0), [wrong]);
        // Un serveur inconnu ne reçoit jamais la session.
        for host in ["https://tuyaus.com.exemple.com", "http://apigw.tuyaus.com", "https://a@apigw.tuyaus.com", ""] {
            assert_eq!(door(host), None, "{host}");
        }
        // Personne ne balaie le code.
        let (number, _) = fetched(&account.link_with(&fields("abc"), 0));
        account.answered(number, reply(json!({"success": true, "result": {"qrcode": "qr"}})), 0);
        assert_eq!(account.timer(SCAN_PATIENCE_MS), [Action::Step(Step::Failed(TOO_LATE.into()))]);
        assert_eq!(account.wake_ms(), None);
    }

    #[test]
    fn a_refused_session_is_renewed_once_then_expires() {
        let (mut account, number) = linked();
        let dead = || reply(json!({"success": false, "code": 1004, "msg": "sign invalid"}));
        let (number, url) = fetched(&account.answered(number, dead(), 10_000));
        assert_eq!(url, "https://apigw.tuyaus.com/v1.0/m/token/durable");
        let new = json!({"accessToken": "court2", "refreshToken": "durable2", "expireTime": 7200, "uid": "u"});
        let new = sealed(&account, number, &new);
        let actions = account.answered(number, new, 10_000);
        assert_eq!(actions[0], Action::Save);
        assert!(String::from_utf8(account.saved()).unwrap().contains("durable2"));
        let (number, url) = fetched(&actions);
        assert!(url.ends_with("/users/homes"));
        // Une panne du service ne perd pas le compte.
        account.answered(number, Err(Lost::TooSlow), 10_000);
        assert!(!account.expired);
        let (number, _) = fetched(&account.timer(60_000));
        let (number, _) = fetched(&account.answered(number, dead(), 60_000));
        let actions = account.answered(number, dead(), 60_000);
        assert!(actions.contains(&Action::Expired));
        let mut again = Account::new(&account.saved());
        assert!(again.start(0).contains(&Action::Expired));
        assert_eq!(again.wake_ms(), None);
    }

    #[test]
    fn messages_arrive_on_the_open_connection() {
        let (mut account, number) = linked();
        let homes = sealed(&account, number, &json!([{"ownerId": "77"}]));
        let actions = account.answered(number, homes, 10_000);
        let live = actions.iter().find_map(|action| match action {
            Action::Fetch(number, request) if request.url.ends_with("/access/config") => Some(*number),
            _ => None,
        });
        let access = |url: &str| {
            json!({"url": url, "clientId": "c", "username": "n", "password": "p", "expireTime": 7200,
                "topic": {"ownerId": {"sub": "o/{ownerId}"}, "devId": {"sub": "d/{devId}"}}})
        };
        let answer = sealed(&account, live.unwrap(), &access("ssl://m1.tuyaus.com:8883"));
        let actions = account.answered(live.unwrap(), answer, 10_000);
        assert!(actions.contains(&Action::Open { host: "m1.tuyaus.com".into(), port: 8883, authority: None }));
        let hello = Hello { client: "c", user: "n", password: Some("p"), alive_s: ALIVE_S };
        let (mut talk, hello) = Talk::new(&hello, 0);
        assert_eq!(account.opened(10_000), [Action::Send(hello)]);
        let actions = account.received(b"\x20\x02\x00\x00", 10_000);
        assert!(actions.contains(&Action::Send(talk.subscribe(["o/77"], false))));
        let topics = account.stream.as_ref().unwrap().access.topic.named(&crate::live::follow(&[], &[("a", true)]));
        assert_eq!(topics, ["d/a/pen"]);
        // Muet trop longtemps, le courtier est quitté.
        assert!(account.timer(40_000).contains(&Action::Send(vec![0xC0, 0])));
        assert!(account.timer(85_000).contains(&Action::Close));
        assert!(account.stream.is_none());
        assert!(!account.open(serde_json::from_value(access("tcp://m1.tuyaus.com:1883")).unwrap(), 0, &mut Vec::new()));
        assert!(!account.open(serde_json::from_value(access("ssl://exemple.com:8883")).unwrap(), 0, &mut Vec::new()));
    }
}
