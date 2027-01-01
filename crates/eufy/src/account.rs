use std::fmt;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ADDRESSES, Lost, Reply, Request};

/// L'application eufy Clean, telle qu'elle se présente au service. Ces deux valeurs sont
/// publiques : elles sont les mêmes pour tout le monde.
const CLIENT: &str = "eufyhome-app";
const CLIENT_SECRET: &str = "GQCpr9dSp3uQpsOMgJ4xQ";
const AGENT: &str = "EufyHome-Android-3.1.3-753";
/// Le nom de l'application, dans les demandes et dans les sujets du courtier.
pub(crate) const APP: &str = "eufy_home";
/// Le seul domaine des courtiers d'eufy.
const BROKERS: &str = ".anker.com";
const PORT: u16 = 8883;
const MAX_TEXT: usize = 500;
const MAX_PEM: usize = 16 * 1024;

const UNREACHABLE: &str = "eufy ne répond pas. Réessaie plus tard.";
const UNREADABLE: &str = "eufy a répondu d'une façon que Genkano ne comprend pas encore.";
const DENIED: &str = "eufy refuse ce courriel ou ce mot de passe.";

/// Ce qui relie la maison au compte, à garder en secret. Le mot de passe n'y est pas.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Un numéro tiré au hasard, qui tient lieu de téléphone.
    phone: String,
    /// Le jeton de la connexion.
    access: String,
    /// La personne, et le jeton qui ouvre ses aspirateurs.
    user: String,
    token: String,
    broker: Broker,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Account(…)")
    }
}

/// Le courtier MQTT du compte, toujours chiffré, et de quoi s'y présenter.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Broker {
    /// Son nom.
    pub host: String,
    /// Son port.
    pub port: u16,
    /// Le certificat du compte, en PEM.
    pub certificate: String,
    /// Sa clé, en PEM.
    pub key: String,
    /// Le nom du compte, sans mot de passe.
    pub username: String,
    /// L'autorité qui garantit le courtier, en plus des autorités publiques.
    pub authority: Option<String>,
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Broker").field("host", &self.host).finish_non_exhaustive()
    }
}

/// Ce qui suit une réponse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Une autre demande.
    Ask(Request),
    /// Le compte est relié.
    Done(Box<Account>),
    /// Rien n'est relié : eufy refuse, et pourquoi.
    Refused(&'static str),
    /// Rien n'est relié : eufy n'a pas répondu comme prévu. Le compte vaut peut-être encore.
    Failed(&'static str),
}

enum Stage {
    Login,
    User,
    Broker,
}

/// Une connexion au compte, en trois demandes. Elle sert aussi à renouveler ce qu'un
/// compte a reçu, sans le mot de passe.
pub struct Login {
    stage: Stage,
    phone: String,
    access: String,
    user: String,
    token: String,
}

impl Login {
    /// Commence avec ce que la personne a écrit, oublié aussitôt. `phone` est un numéro
    /// tiré au hasard, en seize chiffres hexadécimaux.
    pub fn start(email: &str, password: &str, phone: String) -> (Self, Step) {
        let email = email.trim();
        if email.is_empty() || password.is_empty() || email.len().max(password.len()) > MAX_TEXT {
            return (Self::at(Stage::Login, phone, String::new()), Step::Refused(DENIED));
        }
        let body = json!({
            "email": email, "password": password, "client_id": CLIENT, "client_secret": CLIENT_SECRET,
        });
        let headers = vec![("category", "Home".into()), ("openudid", phone.clone()), ("clienttype", "1".to_owned())];
        let request = request(format!("{}/v1/user/email/login", ADDRESSES[0]), headers, Some(&body));
        (Self::at(Stage::Login, phone, String::new()), Step::Ask(request))
    }

    /// Recommence avec le jeton déjà reçu.
    pub fn again(account: &Account) -> (Self, Request) {
        let login = Self::at(Stage::User, account.phone.clone(), account.access.clone());
        let request = login.ask_user();
        (login, request)
    }

    fn at(stage: Stage, phone: String, access: String) -> Self {
        Self { stage, phone, access, user: String::new(), token: String::new() }
    }

    fn ask_user(&self) -> Request {
        let headers = vec![
            ("category", "Home".to_owned()),
            ("token", self.access.clone()),
            ("openudid", self.phone.clone()),
            ("clienttype", "2".to_owned()),
        ];
        request(format!("{}/v1/user/user_center_info", ADDRESSES[1]), headers, None)
    }

    /// La réponse à la dernière demande.
    pub fn answered(&mut self, reply: Result<Reply, Lost>) -> Step {
        let Ok(Reply { status, body }) = reply else { return Step::Failed(UNREACHABLE) };
        if status >= 500 || status == 429 {
            return Step::Failed(UNREACHABLE);
        }
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        let text = |at: &str| answer.pointer(at).and_then(Value::as_str).map(str::trim).filter(|text| fits(text));
        match self.stage {
            Stage::Login => {
                let Some(access) = text("/access_token") else {
                    // Une réponse sans jeton est un refus, avec un texte en anglais.
                    return if answer.is_object() { Step::Refused(DENIED) } else { Step::Failed(UNREADABLE) };
                };
                self.access = access.to_owned();
                self.stage = Stage::User;
                Step::Ask(self.ask_user())
            }
            Stage::User => {
                let (Some(user), Some(token)) = (text("/user_center_id"), text("/user_center_token")) else {
                    let refused = status == 401 || answer["res_code"] == 401;
                    return if refused { Step::Refused(DENIED) } else { Step::Failed(UNREADABLE) };
                };
                (self.user, self.token) = (user.to_owned(), token.to_owned());
                self.stage = Stage::Broker;
                let url = format!("{}/app/devicemanage/get_user_mqtt_info", ADDRESSES[2]);
                Step::Ask(signed(url, &self.phone, &self.user, &self.token, &json!({})))
            }
            Stage::Broker => match broker(&answer["data"]) {
                Some(broker) => Step::Done(Box::new(Account {
                    phone: self.phone.clone(),
                    access: self.access.clone(),
                    user: self.user.clone(),
                    token: self.token.clone(),
                    broker,
                })),
                None => Step::Failed(UNREADABLE),
            },
        }
    }
}

/// Les blocs de ce genre dans un texte PEM, en DER. « PRIVATE KEY » prend aussi
/// « RSA PRIVATE KEY » et « EC PRIVATE KEY ».
pub(crate) fn pem(text: &str, kind: &str) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut rest = text;
    while let Some((label, after)) = rest.split_once("-----BEGIN ").and_then(|(_, after)| after.split_once("-----")) {
        let Some((body, after)) = after.split_once("-----END ") else { break };
        rest = after;
        let body: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        if label.ends_with(kind)
            && let Ok(der) = BASE64_STANDARD.decode(body)
        {
            all.push(der);
        }
    }
    all
}

/// Un texte court, qui tient dans un en-tête.
fn fits(text: &str) -> bool {
    (1..=4 * MAX_TEXT).contains(&text.len()) && text.chars().all(|c| c.is_ascii_graphic())
}

fn broker(data: &Value) -> Option<Broker> {
    let text = |name: &str| data[name].as_str().map(str::trim).filter(|text| !text.is_empty());
    let host = text("endpoint_addr")?;
    let host = host.split_once("://").map_or(host, |(_, host)| host).trim_end_matches('/');
    let (host, port) = host.split_once(':').unwrap_or((host, ""));
    // Le port est toujours le même, sauf celui d'un courtier simulé.
    let port = if cfg!(feature = "simulated") { port.parse().ok()? } else { PORT };
    let host = host.to_ascii_lowercase();
    let plain = host.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
    if !plain || !(host.ends_with(BROKERS) || cfg!(feature = "simulated") && host == "127.0.0.1") {
        return None;
    }
    let pem = |name: &str| text(name).filter(|text| text.len() <= MAX_PEM).map(str::to_owned);
    Some(Broker {
        host,
        port,
        certificate: pem("certificate_pem")?,
        key: pem("private_key")?,
        username: text("thing_name").filter(|name| fits(name))?.to_owned(),
        authority: pem("aws_root_ca1_pem"),
    })
}

fn request(url: String, mut headers: Vec<(&'static str, String)>, body: Option<&Value>) -> Request {
    headers.push(("user-agent", AGENT.to_owned()));
    if body.is_some() {
        headers.push(("content-type", "application/json".to_owned()));
    }
    Request { url, headers, body: body.map(|body| body.to_string().into_bytes()) }
}

/// Une demande au service des aspirateurs, où la personne est reconnue par son résumé.
fn signed(url: String, phone: &str, user: &str, token: &str, body: &Value) -> Request {
    let digest: String = Md5::digest(user.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    let headers = vec![
        ("openudid", phone.to_owned()),
        ("os-version", "Android".to_owned()),
        ("model-type", "PHONE".to_owned()),
        ("app-name", APP.to_owned()),
        ("x-auth-token", token.to_owned()),
        ("gtoken", digest),
    ];
    request(url, headers, Some(body))
}

impl Account {
    /// Son courtier.
    pub fn broker(&self) -> &Broker {
        &self.broker
    }

    /// Le nom d'une nouvelle connexion au courtier : il n'en accepte qu'une par nom.
    pub fn client(&self, now_ms: u64) -> String {
        format!("android-{APP}-eufy_android_{}_{}-{now_ms}", self.phone, self.user)
    }

    pub(crate) fn user(&self) -> &str {
        &self.user
    }

    pub(crate) fn list(&self) -> Request {
        let url = format!("{}/app/devicerelation/get_device_list", ADDRESSES[2]);
        signed(url, &self.phone, &self.user, &self.token, &json!({"attribute": 3}))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nAQID\nBA==\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nBQ==\n-----END CERTIFICATE-----\n";
    const KEY: &str = "-----BEGIN RSA PRIVATE KEY-----\r\nBgc=\r\n-----END RSA PRIVATE KEY-----";

    pub(crate) fn reply(body: &Value) -> Result<Reply, Lost> {
        Ok(Reply { status: 200, body: body.to_string().into_bytes() })
    }

    pub(crate) fn given() -> Value {
        json!({"code": 0, "data": {
            "endpoint_addr": "aiot-mqtt-us.anker.com", "certificate_pem": CERTIFICATE, "private_key": KEY,
            "thing_name": "chose", "aws_root_ca1_pem": CERTIFICATE,
        }})
    }

    pub(crate) fn account() -> Account {
        let (mut login, _) = Login::start("a@b.example", "secret", "0011223344556677".into());
        login.answered(reply(&json!({"access_token": "court"})));
        login.answered(reply(&json!({"user_center_id": "moi", "user_center_token": "centre"})));
        let Step::Done(account) = login.answered(reply(&given())) else { panic!("compte relié") };
        *account
    }

    fn header<'a>(request: &'a Request, name: &str) -> &'a str {
        &request.headers.iter().find(|(known, _)| *known == name).unwrap().1
    }

    #[test]
    fn a_login_takes_three_steps_and_forgets_the_password() {
        let (mut login, first) = Login::start(" a@b.example ", " secret ", "0011223344556677".into());
        let Step::Ask(first) = first else { panic!("demande") };
        let body: Value = serde_json::from_slice(first.body.as_ref().unwrap()).unwrap();
        // Une espace peut faire partie d'un mot de passe.
        assert_eq!((&body["email"], &body["password"]), (&"a@b.example".into(), &" secret ".into()));
        assert!(!format!("{first:?}").contains("secret"));

        let Step::Ask(user) = login.answered(reply(&json!({"access_token": "court"}))) else { panic!("demande") };
        assert_eq!((header(&user, "token"), user.body.is_none()), ("court", true));
        let given_user = json!({"user_center_id": "moi", "user_center_token": "centre"});
        let Step::Ask(broker) = login.answered(reply(&given_user)) else { panic!("demande") };
        assert_eq!(header(&broker, "x-auth-token"), "centre");
        // Calculé avec md5sum.
        assert_eq!(header(&broker, "gtoken"), "8f8ad28dd6debff410e630ae13436709");

        let Step::Done(account) = login.answered(reply(&given())) else { panic!("compte relié") };
        assert_eq!(account.broker().host, "aiot-mqtt-us.anker.com");
        let saved = serde_json::to_vec(&account).unwrap();
        assert!(!String::from_utf8_lossy(&saved).contains("secret"));
        assert_eq!(serde_json::from_slice::<Account>(&saved).unwrap(), *account);
        assert!(!format!("{account:?}{:?}", account.broker()).contains("PRIVATE"));
        assert_eq!(account.client(5), "android-eufy_home-eufy_android_0011223344556677_moi-5");
    }

    #[test]
    fn a_refusal_is_not_a_breakdown() {
        let start = || Login::start("a@b.example", "secret", "00".into()).0;
        // La vraie réponse du service à un mauvais mot de passe.
        let wrong = json!({"res_code": 0, "message": "Password length error"});
        assert_eq!(start().answered(reply(&wrong)), Step::Refused(DENIED));
        assert_eq!(start().answered(Err(Lost)), Step::Failed(UNREACHABLE));
        assert_eq!(start().answered(Ok(Reply { status: 503, body: vec![] })), Step::Failed(UNREACHABLE));
        assert_eq!(start().answered(Ok(Reply { status: 200, body: b"<html>".into() })), Step::Failed(UNREADABLE));
        assert_eq!(Login::start(" ", "secret", "00".into()).1, Step::Refused(DENIED));

        // La vraie réponse du service à un vieux jeton.
        let old = json!({"res_code": 401, "message": "", "user_center_token": "", "user_center_id": ""});
        let (mut again, request) = Login::again(&account());
        assert_eq!(header(&request, "token"), "court");
        assert_eq!(again.answered(reply(&old)), Step::Refused(DENIED));
    }

    #[test]
    fn a_broker_is_always_one_of_eufy() {
        let read = |host: &str| {
            let mut given = given();
            given["data"]["endpoint_addr"] = host.into();
            broker(&given["data"]).map(|broker| broker.host)
        };
        for good in ["mqtts://aiot-mqtt-eu.anker.com:8883/", "AIOT-mqtt-eu.anker.com"] {
            assert_eq!(read(good).as_deref(), Some("aiot-mqtt-eu.anker.com"), "{good}");
        }
        for wrong in ["", "192.168.1.2", "anker.com.example", "fauxanker.com", "a/b.anker.com", "a@b.anker.com"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_pem_text_gives_its_blocks() {
        assert_eq!(pem(CERTIFICATE, "CERTIFICATE"), [vec![1, 2, 3, 4], vec![5]]);
        assert_eq!(pem(KEY, "PRIVATE KEY"), [[6, 7]]);
        for wrong in ["", "AQID", "-----BEGIN CERTIFICATE-----\nAQID", "-----BEGIN CERTIFICATE-----\n*\n-----END "] {
            assert!(pem(wrong, "CERTIFICATE").is_empty(), "{wrong}");
        }
        assert!(pem(KEY, "CERTIFICATE").is_empty());
    }
}
