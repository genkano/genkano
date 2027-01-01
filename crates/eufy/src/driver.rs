//! Tient ensemble le compte, son courtier et ses aspirateurs.

use std::collections::BTreeMap;

use genkano_link::mqtt::{Heard, Hello, Talk};
use genkano_model::{Command, DeviceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::account::pem;
use crate::controller::Touch;
use crate::{Account, Broker, Call, Controller, Link, Login, Lost, Output, Reply, Request, Step};

const ALIVE_S: u16 = 60;
const FIRST_RETRY_MS: u64 = 5_000;
const LONGEST_RETRY_MS: u64 = 5 * 60_000;
/// Après tant d'échecs de suite, le certificat du compte est peut-être périmé.
const FAILURES: u32 = 4;

const UNREACHED: &str = "la connexion en direct d'eufy ne s'ouvre pas (réseau ou certificat)";
const REFUSED: &str = "la connexion en direct d'eufy refuse ce compte";
const CUT: &str = "la connexion en direct d'eufy a été coupée";

/// Ce que l'extension doit faire, dans cet ordre.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// Envoyer cette demande, et rendre sa réponse sous ce numéro.
    Fetch(u64, Request),
    /// Ouvrir la connexion au courtier, à la place de la précédente.
    Open(Door),
    /// Écrire sur cette connexion.
    Send(Vec<u8>),
    /// La fermer.
    Close,
    /// La liaison demandée par la personne est finie : réussie, ou pourquoi non.
    Linked(Result<(), &'static str>),
    /// eufy ne veut plus du compte.
    Expired,
    /// Garder ce que rend [`Driver::saved`].
    Save,
    /// Ce qui concerne la maison. Jamais une demande ni un message du courtier.
    House(Output),
}

/// Où joindre le courtier, et de quoi s'y présenter, en DER.
#[derive(PartialEq, Eq)]
pub struct Door {
    /// Son nom.
    pub host: String,
    /// Son port.
    pub port: u16,
    /// Le certificat du compte.
    pub certificates: Vec<Vec<u8>>,
    /// Sa clé.
    pub key: Vec<u8>,
    /// Ce qui garantit le courtier, en plus des autorités publiques.
    pub authorities: Vec<Vec<u8>>,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Door").field("host", &self.host).field("port", &self.port).finish_non_exhaustive()
    }
}

impl Door {
    fn of(broker: &Broker) -> Option<Self> {
        let key = pem(&broker.key, "PRIVATE KEY").into_iter().next()?;
        let all = pem(&broker.certificate, "CERTIFICATE");
        let authorities = broker.authority.as_deref().map(|text| pem(text, "CERTIFICATE")).unwrap_or_default();
        let Broker { host, port, .. } = broker;
        (!all.is_empty()).then(|| Self { host: host.clone(), port: *port, certificates: all, key, authorities })
    }
}

enum Purpose {
    Call(Call),
    Link,
    Renew,
}

/// La connexion au courtier.
enum Stream {
    /// Rien avant ce moment.
    Closed {
        retry_ms: u64,
    },
    Opening,
    Open {
        client: String,
        talk: Talk,
    },
}

#[derive(Serialize, Deserialize)]
struct Memory {
    account: Account,
    devices: Value,
}

/// Suit un compte eufy et le relie.
pub struct Driver {
    controller: Option<Controller>,
    asked: BTreeMap<u64, Purpose>,
    last: u64,
    linking: Option<Login>,
    renewing: Option<Login>,
    stream: Stream,
    failures: u32,
}

impl Driver {
    /// Reprend ce qui était gardé. Sans compte, rien ne part avant [`link_with`](Self::link_with).
    pub fn new(saved: &[u8]) -> Self {
        let memory: Option<Memory> = serde_json::from_slice(saved).ok();
        let controller =
            memory.map(|Memory { account, devices }| Controller::new(account, devices.to_string().as_bytes()));
        Self {
            controller,
            asked: BTreeMap::new(),
            last: 0,
            linking: None,
            renewing: None,
            stream: Stream::Closed { retry_ms: 0 },
            failures: 0,
        }
    }

    /// Ce qui doit survivre à un redémarrage, à garder en secret.
    pub fn saved(&self) -> Vec<u8> {
        let Some(controller) = &self.controller else { return Vec::new() };
        let devices = serde_json::from_slice(&controller.saved()).unwrap_or_default();
        serde_json::to_vec(&Memory { account: controller.account().clone(), devices }).unwrap_or_default()
    }

    /// Commence.
    pub fn start(&mut self, now_ms: u64) -> Vec<Action> {
        if self.controller.is_none() {
            // Un compte oublié emporte ses appareils.
            return vec![Action::House(Output::Devices(Vec::new()))];
        }
        let mut out = Vec::new();
        self.with(&mut out, |controller| controller.start(now_ms));
        out.extend(self.timer(now_ms));
        out
    }

    /// La personne relie son compte.
    pub fn link_with(&mut self, email: &str, password: &str) -> Vec<Action> {
        self.cancelled();
        let mut phone = [0; 8];
        if getrandom::fill(&mut phone).is_err() {
            return vec![Action::Linked(Err("le hasard manque sur cet appareil"))];
        }
        let phone = format!("{:016x}", u64::from_be_bytes(phone));
        let (login, step) = Login::start(email, password, phone);
        match step {
            Step::Ask(request) => {
                self.linking = Some(login);
                vec![self.fetch(Purpose::Link, request)]
            }
            Step::Refused(reason) | Step::Failed(reason) => vec![Action::Linked(Err(reason))],
            Step::Done(_) => Vec::new(),
        }
    }

    /// La personne renonce.
    pub fn cancelled(&mut self) {
        self.linking = None;
        self.asked.retain(|_, purpose| !matches!(purpose, Purpose::Link));
    }

    fn fetch(&mut self, purpose: Purpose, request: Request) -> Action {
        self.last += 1;
        self.asked.insert(self.last, purpose);
        Action::Fetch(self.last, request)
    }

    /// La réponse à une demande.
    pub fn answered(&mut self, number: u64, reply: Result<Reply, Lost>, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        match self.asked.remove(&number) {
            Some(Purpose::Call(call)) => {
                self.with(&mut out, |controller| controller.answered(call, reply, now_ms));
            }
            Some(Purpose::Link) => {
                let Some(mut login) = self.linking.take() else { return out };
                match login.answered(reply) {
                    Step::Ask(request) => {
                        self.linking = Some(login);
                        out.push(self.fetch(Purpose::Link, request));
                    }
                    Step::Done(account) => {
                        // La même personne retrouve ses aspirateurs tels quels.
                        let before = self.controller.as_ref().filter(|known| known.account().user() == account.user());
                        let devices = before.map(Controller::saved).unwrap_or_default();
                        self.controller = Some(Controller::new(*account, &devices));
                        // L'extension redémarre aussitôt : elle se connectera alors.
                        out.extend([Action::Save, Action::Linked(Ok(()))]);
                    }
                    Step::Refused(reason) | Step::Failed(reason) => out.push(Action::Linked(Err(reason))),
                }
            }
            Some(Purpose::Renew) => {
                let Some(mut login) = self.renewing.take() else { return out };
                match login.answered(reply) {
                    Step::Ask(request) => {
                        self.renewing = Some(login);
                        out.push(self.fetch(Purpose::Renew, request));
                    }
                    Step::Done(account) => {
                        self.with(&mut out, |controller| controller.renewed(*account, now_ms));
                        out.push(Action::Save);
                    }
                    Step::Refused(_) => {
                        self.with(&mut out, |controller| controller.stale(true, now_ms));
                        out.push(Action::Expired);
                    }
                    Step::Failed(_) => self.with(&mut out, |controller| controller.stale(false, now_ms)),
                }
            }
            None => {}
        }
        out
    }

    /// Fait ce que demandent les aspirateurs.
    fn with(&mut self, out: &mut Vec<Action>, act: impl FnOnce(&mut Controller) -> Vec<Output>) {
        let Some(controller) = &mut self.controller else { return };
        for output in act(controller) {
            match output {
                Output::Fetch(call, request) => out.push(self.fetch(Purpose::Call(call), request)),
                Output::Renew => self.renew(out),
                Output::Subscribe(topic) => {
                    if let Stream::Open { talk, .. } = &mut self.stream {
                        out.push(Action::Send(talk.subscribe([topic.as_str()], true)));
                    }
                }
                Output::Publish(topic, payload) => {
                    if let Stream::Open { talk, .. } = &mut self.stream {
                        out.push(Action::Send(talk.publish(&topic, &payload).1));
                    }
                }
                Output::Save => out.push(Action::Save),
                other => out.push(Action::House(other)),
            }
        }
    }

    fn renew(&mut self, out: &mut Vec<Action>) {
        if self.renewing.is_some() {
            return;
        }
        let Some(controller) = &self.controller else { return };
        let (login, request) = Login::again(controller.account());
        self.renewing = Some(login);
        out.push(self.fetch(Purpose::Renew, request));
    }

    /// La connexion est ouverte : se présente.
    pub fn opened(&mut self, now_ms: u64) -> Vec<Action> {
        let Some(controller) = &self.controller else { return Vec::new() };
        let account = controller.account();
        let client = account.client(now_ms);
        let hello = Hello { client: &client, user: &account.broker().username, password: None, alive_s: ALIVE_S };
        let (talk, bytes) = Talk::new(&hello, now_ms);
        self.stream = Stream::Open { client, talk };
        vec![Action::Send(bytes)]
    }

    /// Des octets arrivent sur la connexion.
    pub fn received(&mut self, bytes: &[u8], now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        let Stream::Open { client, talk } = &mut self.stream else { return out };
        let client = client.clone();
        let Ok(all) = talk.received(bytes, now_ms) else {
            self.hang(CUT, now_ms, &mut out);
            return out;
        };
        for heard in all {
            match heard {
                Heard::Welcome => {
                    self.failures = 0;
                    self.with(&mut out, |controller| controller.connected(client.clone(), now_ms));
                }
                Heard::Refused => {
                    self.hang(REFUSED, now_ms, &mut out);
                    return out;
                }
                Heard::Message { topic, payload } => {
                    self.with(&mut out, |controller| controller.message(&topic, &payload, now_ms));
                }
                Heard::Reply(bytes) => out.push(Action::Send(bytes)),
                Heard::Taken(_) => {}
            }
        }
        out
    }

    /// La connexion est coupée, ou n'a pas pu s'ouvrir.
    pub fn closed(&mut self, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        let reason = if matches!(self.stream, Stream::Open { .. }) { CUT } else { UNREACHED };
        self.cut(reason, now_ms, &mut out);
        out
    }

    fn hang(&mut self, reason: &'static str, now_ms: u64, out: &mut Vec<Action>) {
        out.push(Action::Close);
        self.cut(reason, now_ms, out);
    }

    fn cut(&mut self, reason: &'static str, now_ms: u64, out: &mut Vec<Action>) {
        let wait = (FIRST_RETRY_MS << self.failures.min(10)).min(LONGEST_RETRY_MS);
        self.stream = Stream::Closed { retry_ms: now_ms.saturating_add(wait) };
        self.failures = self.failures.saturating_add(1);
        self.with(out, |controller| controller.disconnected(reason));
        if self.failures.is_multiple_of(FAILURES) {
            self.renew(out);
        }
    }

    /// Une commande de la maison.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        self.with(&mut out, |controller| controller.command(order, device, command, now_ms));
        out
    }

    /// La personne touche un réglage.
    pub fn adjust(&mut self, request: u64, device: &DeviceId, touch: Touch, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        self.with(&mut out, |controller| controller.adjust(request, device, touch, now_ms));
        out
    }

    /// Du temps a passé.
    pub fn timer(&mut self, now_ms: u64) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(controller) = &self.controller else { return out };
        match &mut self.stream {
            Stream::Closed { retry_ms } if now_ms >= *retry_ms => match Door::of(controller.account().broker()) {
                Some(door) => {
                    self.stream = Stream::Opening;
                    out.push(Action::Open(door));
                }
                None => self.cut(UNREACHED, now_ms, &mut out),
            },
            Stream::Open { talk, .. } => match talk.timer(now_ms) {
                Ok(bytes) => out.extend(bytes.map(Action::Send)),
                Err(_) => self.hang(CUT, now_ms, &mut out),
            },
            _ => {}
        }
        self.with(&mut out, |controller| controller.timer(now_ms));
        out
    }

    /// Quand appeler [`timer`](Self::timer).
    pub fn wake_ms(&self) -> Option<u64> {
        let controller = self.controller.as_ref()?;
        let stream = match &self.stream {
            Stream::Closed { retry_ms } => Some(*retry_ms),
            Stream::Opening => None,
            Stream::Open { talk, .. } => Some(talk.wake_ms()),
        };
        stream.into_iter().chain(controller.wake_ms()).min()
    }

    /// La liaison, si elle a changé depuis la dernière fois.
    pub fn link(&mut self) -> Option<Link> {
        self.controller.as_mut()?.link()
    }
}

#[cfg(test)]
mod tests {
    use genkano_model::{State, Vacuum, VacuumOrder};
    use serde_json::json;

    use super::*;
    use crate::account::tests::{given, reply};
    use crate::robot::tests::status;

    fn fetched(out: &[Action]) -> u64 {
        out.iter().find_map(|action| if let Action::Fetch(number, _) = action { Some(*number) } else { None }).unwrap()
    }

    /// Un compte relié, par les trois demandes.
    fn linked() -> Vec<u8> {
        let mut driver = Driver::new(&[]);
        assert_eq!((driver.start(1), driver.wake_ms()), (vec![Action::House(Output::Devices(vec![]))], None));
        let out = driver.link_with("a@b.example", "secret");
        let out = driver.answered(fetched(&out), reply(&json!({"access_token": "court"})), 1);
        let user = json!({"user_center_id": "moi", "user_center_token": "centre"});
        let out = driver.answered(fetched(&out), reply(&user), 1);
        let out = driver.answered(fetched(&out), reply(&given()), 1);
        assert_eq!(out, [Action::Save, Action::Linked(Ok(()))]);
        driver.saved()
    }

    fn list() -> Value {
        json!({"code": 0, "data": {"devices": [
            {"device": {"device_sn": "AAA", "device_model": "T2351", "alias_name": "Robert", "dps": {"163": "40"}}},
        ]}})
    }

    const WELCOME: [u8; 4] = [0x20, 2, 0, 0];

    fn open(driver: &mut Driver, now_ms: u64) -> Vec<Action> {
        assert!(matches!(&driver.opened(now_ms)[..], [Action::Send(hello)] if hello[0] == 0x10));
        driver.received(&WELCOME, now_ms)
    }

    #[test]
    fn a_linked_account_follows_its_robot() {
        let mut driver = Driver::new(&linked());
        let out = driver.start(1);
        let door =
            out.iter().find_map(|action| if let Action::Open(door) = action { Some(door) } else { None }).unwrap();
        assert_eq!((door.host.as_str(), door.port, door.certificates.len()), ("aiot-mqtt-us.anker.com", 8883, 2));
        driver.answered(fetched(&out), reply(&list()), 1);
        let out = open(&mut driver, 2);
        // Ses réponses et sa carte, puis une question et la demande de la carte.
        let first = |action: &Action| if let Action::Send(bytes) = action { bytes[0] } else { 0 };
        assert_eq!(out.iter().map(first).collect::<Vec<_>>(), [0x82, 0x82, 0x32, 0x32, 0x32]);

        let told = json!({"payload": {"data": {"153": status(3, None)}}}).to_string();
        let topic = "cmd/eufy_home/T2351/AAA/res";
        let size = 2 + topic.len() + told.len();
        let mut packet = vec![0x30, u8::try_from(size).unwrap()];
        packet.extend([0, u8::try_from(topic.len()).unwrap()]);
        packet.extend([topic.as_bytes(), told.as_bytes()].concat());
        let out = driver.received(&packet, 3);
        let id = DeviceId::new("AAA").unwrap();
        assert!(out.contains(&Action::House(Output::State(id.clone(), State::Vacuum(Vacuum::Docked)))), "{out:?}");
        let out = driver.command(7, &id, Command::SetVacuum(VacuumOrder::Clean), 4);
        assert!(matches!(&out[..], [Action::House(Output::Sent(7, _)), Action::Send(_)]), "{out:?}");

        // Le silence du courtier ferme la connexion, puis elle se rouvre.
        let out = driver.timer(120_000);
        let lost = [Output::Warning(CUT.into()), Output::Available(id, false)].map(Action::House);
        assert_eq!((&out[0], &out[1..3]), (&Action::Close, &lost[..]));
        assert_eq!(driver.wake_ms(), Some(125_000));
        assert!(matches!(&driver.timer(125_000)[..], [Action::Open(_)]));
    }

    #[test]
    fn a_broker_that_stays_closed_asks_for_a_new_certificate() {
        let mut driver = Driver::new(&linked());
        driver.start(1);
        let mut now_ms = 1;
        for failure in 1..FAILURES {
            // Dit une seule fois dans le journal.
            assert_eq!(driver.closed(now_ms).len(), usize::from(failure == 1));
            now_ms = driver.wake_ms().unwrap();
            driver.timer(now_ms);
        }
        let out = driver.closed(now_ms);
        let old = json!({"res_code": 401, "user_center_token": "", "user_center_id": ""});
        let out = driver.answered(fetched(&out), reply(&old), now_ms);
        assert_eq!(out, [Action::Expired]);
        assert!(driver.link().unwrap().trouble);
        // Le certificat vaut peut-être encore.
        assert!(matches!(&driver.timer(now_ms + LONGEST_RETRY_MS)[..], [Action::Open(_)]));
    }

    #[test]
    fn a_person_can_give_up_or_be_refused() {
        let mut driver = Driver::new(&[]);
        assert!(matches!(&driver.link_with(" ", "secret")[..], [Action::Linked(Err(_))]));
        let number = fetched(&driver.link_with("a@b.example", "secret"));
        driver.cancelled();
        assert!(driver.answered(number, reply(&json!({"access_token": "court"})), 1).is_empty());
        let number = fetched(&driver.link_with("a@b.example", "secret"));
        let wrong = json!({"res_code": 0, "message": "Password length error"});
        assert!(matches!(&driver.answered(number, reply(&wrong), 1)[..], [Action::Linked(Err(_))]));
        assert!(driver.saved().is_empty());
    }
}
