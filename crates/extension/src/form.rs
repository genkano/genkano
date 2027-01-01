//! Un compte relié avec ce que la personne écrit dans Genkano : un courriel, un mot de
//! passe, une clé. La fiche décrit les demandes, l'hôte les fait et n'en garde que le
//! jeton durable.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest, Md5};
use reqwest::header::{CONTENT_LENGTH, HeaderName, HeaderValue};
use reqwest::{Body, Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::account::{Access, AskError, LinkError, Tokens, exchange, page};
use crate::cards::clean;
use crate::manifest::InvalidManifest;

const MAX_FIELDS: usize = 6;
const MAX_ID: usize = 20;
const MAX_LABEL: usize = 40;
const MAX_HEADERS: usize = 10;
const MAX_TEXT: usize = 300;
const MAX_BODY: usize = 4 * 1024;
const MAX_ROUNDS: u8 = 5;
/// Une réponse de connexion a peu d'étages et de refus.
const MAX_LIST: usize = 10;
/// Ce qu'une personne écrit.
const MAX_WRITTEN: usize = 500;
const SHORTEST_S: u32 = 5 * 60;
const LONGEST_S: u32 = 30 * 24 * 60 * 60;

const ACCESS: &str = "access";
const REFRESH: &str = "refresh";
const NOW: &str = "now";
const SIGNATURE: &str = "signature";

/// Ce qu'une personne doit écrire, et ce que l'hôte en fait. Un nom entre doubles
/// accolades, comme `{{email}}`, est remplacé dans une demande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawForm")]
pub(crate) struct Form {
    fields: Vec<Field>,
    /// La page du service où trouver une clé.
    #[serde(skip_serializing_if = "Option::is_none")]
    help: Option<String>,
    login: Step,
    renew: Step,
    /// Le temps d'un jeton, en secondes.
    lasts_s: u32,
    /// Ce qui, dans une réponse, dit qu'un code manque.
    #[serde(skip_serializing_if = "Option::is_none")]
    code_at: Option<String>,
    /// Ce qui, dans une réponse, dit que le jeton ne vaut plus.
    #[serde(skip_serializing_if = "Option::is_none")]
    refused: Option<Refused>,
    /// Le secret public de l'application, pour `{{signature}}` : HMAC-MD5 du corps, avec
    /// comme clé le MD5 du jeton suivi de ce secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    hmac_md5: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawForm {
    fields: Vec<Field>,
    #[serde(default)]
    help: Option<String>,
    login: Step,
    renew: Step,
    lasts_s: u32,
    #[serde(default)]
    code_at: Option<String>,
    #[serde(default)]
    refused: Option<Refused>,
    #[serde(default)]
    hmac_md5: Option<String>,
}

/// Un champ à remplir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    id: String,
    label: String,
    /// Il ne se montre pas pendant qu'il s'écrit.
    #[serde(default)]
    secret: bool,
    /// Il part après avoir été résumé par MD5 autant de fois.
    #[serde(default, skip_serializing_if = "none")]
    md5: u8,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "demandé par serde")]
fn none(rounds: &u8) -> bool {
    *rounds == 0
}

/// Une demande JSON, et où lire les jetons dans sa réponse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    body: Map<String, Value>,
    access: String,
    refresh: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Refused {
    at: String,
    values: BTreeSet<String>,
}

impl TryFrom<RawForm> for Form {
    type Error = InvalidManifest;

    fn try_from(raw: RawForm) -> Result<Self, InvalidManifest> {
        let RawForm { mut fields, help, login, renew, lasts_s, code_at, refused, hmac_md5 } = raw;
        for field in &mut fields {
            field.label = clean(&field.label);
        }
        let ids: BTreeSet<_> = fields.iter().map(|field| field.id.as_str()).collect();
        let good = |Field { id, label, md5, .. }: &Field| {
            let plain = id.chars().all(|c| c.is_ascii_lowercase() || c == '_');
            (1..=MAX_ID).contains(&id.len())
                && plain
                && ![ACCESS, REFRESH, NOW, SIGNATURE].contains(&id.as_str())
                && (1..=MAX_LABEL).contains(&label.chars().count())
                && *md5 <= MAX_ROUNDS
        };
        let pointers = code_at.iter().chain(refused.iter().map(|refused| &refused.at));
        let secret = |text: &String| (1..=MAX_TEXT).contains(&text.len()) && text.chars().all(|c| c.is_ascii_graphic());
        let sound = (1..=MAX_FIELDS).contains(&fields.len())
            && ids.len() == fields.len()
            && fields.iter().all(good)
            && help.as_ref().is_none_or(|help| help_page(help))
            && login.is_sound(|name| name == NOW || ids.contains(name))
            && renew.is_sound(|name| [NOW, REFRESH].contains(&name))
            && (SHORTEST_S..=LONGEST_S).contains(&lasts_s)
            && pointers.into_iter().all(|at| pointer(at))
            && refused.as_ref().is_none_or(|refused| (1..=MAX_LIST).contains(&refused.values.len()))
            && hmac_md5.as_ref().is_none_or(secret);
        if !sound {
            return Err(InvalidManifest::Account);
        }
        Ok(Self { fields, help, login, renew, lasts_s, code_at, refused, hmac_md5 })
    }
}

/// Une page à ouvrir dans un navigateur peut viser un endroit précis.
pub(crate) fn help_page(text: &str) -> bool {
    text.len() <= MAX_TEXT && text.starts_with("https://") && page(text.split('#').next().unwrap_or_default()).is_some()
}

/// Un endroit dans une réponse JSON, comme `/data/access_token`.
fn pointer(text: &str) -> bool {
    text.starts_with('/') && text.len() <= MAX_TEXT
}

/// Ce qui remplace un nom.
type Values<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);

/// Remplace chaque nom entre doubles accolades. Rend `None` si l'un est inconnu.
fn filled(text: &str, value: Values<'_>) -> Option<String> {
    let mut written = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let (name, next) = after.split_once("}}")?;
        written.push_str(before);
        written.push_str(&value(name)?);
        rest = next;
    }
    written.push_str(rest);
    Some(written)
}

/// Remplace les noms dans tous les textes d'un corps.
fn filled_json(body: &Value, value: Values<'_>) -> Option<Value> {
    Some(match body {
        // Une heure seule s'écrit comme un nombre.
        Value::String(text) if text == "{{now}}" => value(NOW)?.parse::<u64>().ok()?.into(),
        Value::String(text) => filled(text, value)?.into(),
        Value::Array(all) => all.iter().map(|one| filled_json(one, value)).collect::<Option<Vec<_>>>()?.into(),
        Value::Object(all) => {
            let one = |(name, one): (&String, &Value)| Some((name.clone(), filled_json(one, value)?));
            Value::Object(all.iter().map(one).collect::<Option<_>>()?)
        }
        other => other.clone(),
    })
}

fn now_s() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs().to_string()
}

impl Step {
    fn is_sound(&self, known: impl Fn(&str) -> bool + Sync) -> bool {
        let example = |name: &str| known(name).then(|| "1".to_owned());
        let header = |(name, value): (&String, &String)| {
            let value = filled(value, &example).filter(|value| value.len() <= MAX_TEXT);
            HeaderName::try_from(name).is_ok() && value.is_some_and(|value| HeaderValue::try_from(value).is_ok())
        };
        let body = Value::Object(self.body.clone());
        page(&self.url).is_some()
            && self.headers.len() <= MAX_HEADERS
            && self.headers.iter().all(header)
            && body.to_string().len() <= MAX_BODY
            && filled_json(&body, &example).is_some()
            && pointer(&self.access)
            && pointer(&self.refresh)
    }

    async fn ask(&self, client: &Client, value: Values<'_>) -> Result<(StatusCode, Value), AskError> {
        let body = filled_json(&Value::Object(self.body.clone()), value).ok_or(AskError::Unreachable)?;
        let mut request = client.post(&self.url).header("content-type", "application/json").body(body.to_string());
        for (name, text) in &self.headers {
            // Ce que la personne a écrit ne tient pas dans un en-tête.
            let text = filled(text, value).and_then(|text| HeaderValue::try_from(text).ok());
            let mut text = text.ok_or(AskError::Refused)?;
            text.set_sensitive(true);
            request = request.header(name, text);
        }
        let (status, body) = exchange(request).await?;
        if status.is_server_error() {
            tracing::warn!(%status, "le service d'un compte est en panne");
            return Err(AskError::Unreachable);
        }
        Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
    }

    /// Les jetons d'une réponse.
    fn tokens(&self, answer: &Value, lasts_s: u32) -> Option<Tokens> {
        let text = |at: &str| answer.pointer(at)?.as_str().filter(|text| !text.is_empty());
        Tokens::new(text(&self.access)?, Some(text(&self.refresh)?), Duration::from_secs(lasts_s.into()))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn md5(text: &str) -> String {
    hex(&Md5::digest(text.as_bytes()))
}

impl Form {
    /// Ce qui reconnaît le service.
    pub(crate) fn issuer(&self) -> &str {
        &self.login.url
    }

    /// Demande des jetons avec ce que la personne a écrit.
    pub(crate) async fn sign_in(
        &self,
        client: &Client,
        written: &BTreeMap<String, String>,
    ) -> Result<Tokens, LinkError> {
        let mut values = BTreeMap::from([(NOW, now_s())]);
        for Field { id, secret, md5: rounds, .. } in &self.fields {
            let text = written.get(id).filter(|text| text.len() <= MAX_WRITTEN).ok_or(LinkError::Denied)?;
            // Une espace copiée avec une clé ne compte pas, mais un mot de passe peut en avoir.
            let text = if *secret && *rounds > 0 { text } else { text.trim() };
            if text.is_empty() {
                return Err(LinkError::Denied);
            }
            values.insert(id, (0..*rounds).fold(text.to_owned(), |text, _| md5(&text)));
        }
        let (status, answer) =
            self.login.ask(client, &|name| values.get(name).cloned()).await.map_err(|failure| match failure {
                AskError::Refused => LinkError::Denied,
                AskError::TooMany(_) => LinkError::TooMany,
                AskError::Unreachable => LinkError::Unreachable,
            })?;
        if let Some(tokens) = self.login.tokens(&answer, self.lasts_s).filter(|_| status.is_success()) {
            return Ok(tokens);
        }
        let asked = self.code_at.as_ref().and_then(|at| answer.pointer(at));
        let code = asked.is_some_and(|asked| !asked.is_null() && asked.as_array().is_none_or(|all| !all.is_empty()));
        // Le contenu de la réponse peut reprendre ce que la personne a écrit.
        tracing::warn!(%status, code, "le service d'un compte refuse la connexion");
        Err(if code { LinkError::CodeNeeded } else { LinkError::Denied })
    }

    /// Demande un nouveau jeton avec le jeton durable.
    pub(crate) async fn renew(&self, client: &Client, old: &str) -> Result<Tokens, AskError> {
        let value = |name: &str| match name {
            NOW => Some(now_s()),
            REFRESH => Some(old.to_owned()),
            _ => None,
        };
        let (status, answer) = self.renew.ask(client, &value).await?;
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) || self.names_a_refusal(&answer) {
            tracing::warn!(%status, "le service d'un compte refuse le jeton durable");
            return Err(AskError::Refused);
        }
        // Une réponse inattendue n'est pas un refus : le compte reste relié.
        self.renew.tokens(&answer, self.lasts_s).filter(|_| status.is_success()).ok_or_else(|| {
            tracing::warn!(%status, "réponse illisible du service d'un compte");
            AskError::Unreachable
        })
    }

    fn names_a_refusal(&self, answer: &Value) -> bool {
        self.refused.as_ref().is_some_and(|Refused { at, values }| match answer.pointer(at) {
            Some(Value::String(text)) => values.contains(text),
            Some(Value::Number(number)) => values.contains(&number.to_string()),
            _ => false,
        })
    }

    /// Cette réponse dit que le jeton ne vaut plus.
    pub(crate) fn rejects(&self, body: &[u8]) -> bool {
        self.refused.is_some() && serde_json::from_slice(body).is_ok_and(|answer| self.names_a_refusal(&answer))
    }

    /// Écrit le jeton là où l'extension a mis `{{access}}`, puis la signature du corps là
    /// où elle a mis `{{signature}}`.
    pub(crate) fn sign(&self, access: &Access, request: &mut reqwest::Request) -> Option<()> {
        let token = format!("{{{{{ACCESS}}}}}");
        let body = request.body().and_then(Body::as_bytes).unwrap_or_default();
        let body = match std::str::from_utf8(body) {
            Ok(text) if text.contains(&token) => text.replace(&token, access.as_str()).into_bytes(),
            _ => body.to_vec(),
        };
        let signature = match &self.hmac_md5 {
            Some(secret) => {
                let key = md5(&format!("{}{secret}", access.as_str()));
                let mut mac = Hmac::<Md5>::new_from_slice(key.as_bytes()).ok()?;
                mac.update(&body);
                hex(&mac.finalize().into_bytes())
            }
            None => String::new(),
        };
        for value in request.headers_mut().values_mut() {
            let Ok(text) = value.to_str() else { continue };
            let signed = text.replace(&token, access.as_str()).replace(&format!("{{{{{SIGNATURE}}}}}"), &signature);
            if signed != text {
                *value = HeaderValue::try_from(signed).ok()?;
                value.set_sensitive(true);
            }
        }
        request.headers_mut().remove(CONTENT_LENGTH);
        if !body.is_empty() {
            *request.body_mut() = Some(body.into());
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use reqwest::{Method, Request, Url};
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;
    use crate::network::{client, public_roots};

    fn written(server: &str) -> Value {
        json!({
            "fields": [{"id": "email", "label": "Courriel"},
                {"id": "password", "label": "Mot de passe", "secret": true, "md5": 2}, {"id": "key", "label": "Clé"}],
            "help": "https://service.example/#/cle",
            "login": {"url": format!("{server}/login"), "headers": {"apikey": "{{key}}"},
                "body": {"email": "{{email}}", "password": "{{password}}"},
                "access": "/access", "refresh": "/refresh"},
            "renew": {"url": format!("{server}/renew"), "body": {"token": "{{refresh}}", "ts": "{{now}}"},
                "access": "/data/access", "refresh": "/data/refresh"},
            "lasts_s": 3600, "code_at": "/mfa", "refused": {"at": "/code", "values": ["2001", "2002"]},
            "hmac_md5": "sel",
        })
    }

    fn form(server: &str) -> Form {
        serde_json::from_value(written(server)).unwrap()
    }

    #[test]
    fn a_form_is_checked() {
        let whole = written("https://service.example");
        assert_eq!(serde_json::to_value(form("https://service.example")).unwrap()["lasts_s"], 3600);
        for (at, wrong) in [
            ("/fields", json!([])),
            ("/fields/0/id", "password".into()),
            ("/fields/0/id", "access".into()),
            ("/fields/0/id", "Courriel".into()),
            ("/fields/0/label", " ".into()),
            ("/fields/1/md5", 50.into()),
            ("/help", "http://service.example".into()),
            ("/login/url", "http://service.example/login".into()),
            ("/login/headers/apikey", "{{inconnu}}".into()),
            ("/login/headers/apikey", "{{key".into()),
            ("/login/headers/apikey", "a\nb".into()),
            ("/login/body/email", "{{refresh}}".into()),
            ("/renew/body/token", "{{password}}".into()),
            ("/renew/access", "data".into()),
            ("/lasts_s", 1.into()),
            ("/refused/values", json!([])),
            ("/hmac_md5", "".into()),
        ] {
            let mut changed = whole.clone();
            *changed.pointer_mut(at).unwrap() = wrong.clone();
            assert!(serde_json::from_value::<Form>(changed).is_err(), "{at} {wrong}");
        }
    }

    #[test]
    fn a_request_is_signed() {
        let form = form("https://service.example");
        let mut request = Request::new(Method::POST, Url::parse("https://service.example/a").unwrap());
        for (name, value) in [("authorization", "{{access}}"), ("sign", "{{signature}}"), ("other", "{{autre}}")] {
            request.headers_mut().insert(name, value.parse().unwrap());
        }
        *request.body_mut() = Some(r#"{"access_token":"{{access}}"}"#.into());
        form.sign(&Access::new("jeton").unwrap(), &mut request).unwrap();
        assert_eq!(request.body().unwrap().as_bytes().unwrap(), br#"{"access_token":"jeton"}"#);
        assert_eq!(request.headers()["authorization"], "jeton");
        assert_eq!(request.headers()["other"], "{{autre}}");
        // Calculé avec la bibliothèque standard de Python.
        assert_eq!(request.headers()["sign"], "435e840bf124b4a178b60f3528d9908a");
        for wrong in ["", "a b", "a\"b", "a\nb", "{{signature}}"] {
            assert!(Access::new(wrong).is_none(), "{wrong}");
        }
    }

    /// Un service qui répond tour à tour, et raconte ce qu'il reçoit.
    async fn service(answers: Vec<(&'static str, Value)>) -> (String, mpsc::UnboundedReceiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (heard, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = String::new();
                while !request.ends_with('}') {
                    let mut part = [0; 4096];
                    let read = stream.read(&mut part).await.unwrap();
                    request.push_str(std::str::from_utf8(&part[..read]).unwrap());
                }
                let body = body.to_string();
                let answer =
                    format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                stream.write_all(answer.as_bytes()).await.unwrap();
                heard.send(request).unwrap();
            }
        });
        (address, received)
    }

    #[tokio::test]
    async fn what_a_person_writes_becomes_tokens() {
        let good = json!({"access": "court", "refresh": "long"});
        let (server, mut heard) = service(vec![
            ("200 X", good),
            ("200 X", json!({"access": null, "mfa": ["Totp"]})),
            ("400 X", json!({"mfa": null})),
            ("429 X", Value::Null),
            ("503 X", Value::Null),
        ])
        .await;
        let (form, client) = (form(&server), client(public_roots()).unwrap());
        let person = |key: &str| {
            [("email", " a@b.example "), ("password", "secret"), ("key", key)]
                .map(|(name, text)| (name.to_owned(), text.to_owned()))
                .into()
        };
        let tokens = form.sign_in(&client, &person("k1")).await.unwrap();
        assert_eq!(tokens.refresh(), Some("long"));
        let asked = heard.recv().await.unwrap();
        assert!(asked.contains("apikey: k1") && asked.contains(r#""email":"a@b.example""#), "{asked}");
        assert!(asked.contains(&md5(&md5("secret"))) && !asked.contains("secret"), "{asked}");
        for expected in [LinkError::CodeNeeded, LinkError::Denied, LinkError::TooMany, LinkError::Unreachable] {
            assert_eq!(form.sign_in(&client, &person("k1")).await.unwrap_err(), expected);
        }
        // Rien ne part si un champ manque ou ne tient pas dans la demande.
        for wrong in [BTreeMap::new(), person(" "), person("a\nb")] {
            assert_eq!(form.sign_in(&client, &wrong).await.unwrap_err(), LinkError::Denied);
        }
    }

    #[tokio::test]
    async fn a_refusal_written_in_an_answer_is_read() {
        let (server, mut heard) = service(vec![
            ("200 X", json!({"code": "1", "data": {"access": "deux", "refresh": "long2"}})),
            ("200 X", json!({"code": 2002})),
            ("200 X", json!({"code": "3000"})),
            ("429 X\r\nretry-after: 120", Value::Null),
        ])
        .await;
        let (form, client) = (form(&server), client(public_roots()).unwrap());
        assert_eq!(form.renew(&client, "long").await.unwrap().refresh(), Some("long2"));
        let asked = heard.recv().await.unwrap();
        let body: Value = serde_json::from_str(asked.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert!(body["token"] == "long" && body["ts"].is_u64(), "{body}");
        let patience = AskError::TooMany(Duration::from_secs(120));
        for expected in [AskError::Refused, AskError::Unreachable, patience] {
            assert_eq!(form.renew(&client, "long").await.unwrap_err(), expected);
        }
        assert!(form.rejects(br#"{"code":"2001"}"#));
        assert!(!form.rejects(br#"{"code":"1"}"#) && !form.rejects(b"2001"));
    }
}
