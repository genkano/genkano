//! Un compte Smart Life ou Tuya Smart. Tuya ne suit pas OAuth : la personne balaie un
//! code QR avec l'application, puis chaque demande est signée et chiffrée avec le
//! jeton durable. L'extension écrit ses demandes en clair et ne voit aucun jeton.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use getrandom::SysRng;
use getrandom::rand_core::TryRng;
use md5::{Digest, Md5};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, Url};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::hmac;
use rumqttc::{AsyncClient, Event, EventLoop, MqttOptions, NetworkOptions, Packet, QoS, SubscribeFilter};
use rumqttc::{TlsConfiguration, Transport};
use rustls::ClientConfig;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};

use crate::account::LinkError;
use crate::network::{MAX_RESPONSE, Prepared, TIMEOUT, addresses};
use crate::runtime::bindings::genkano::extension::types;
use crate::{Address, LinkedAccount};

const LOGIN: &str = "/v1.0/m/life/home-assistant/qrcode/tokens";
/// Ce que l'application reconnaît dans le code QR.
const SCANNED: &str = "tuyaSmart--qrLogin?token=";
/// L'adresse qui donne accès aux messages du service.
const LIVE: &str = "/v1.0/m/life/ha/access/config";
const MAX_USER_CODE: usize = 32;
const MAX_ID: usize = 64;
/// Un jeton presque fini est remplacé avant de servir.
const MARGIN_MS: u64 = 60_000;
const KEEP_ALIVE: Duration = Duration::from_secs(30);
/// Messages en attente d'envoi.
const OUTGOING: usize = 64;
/// Une connexion ouverte dure au plus ce temps, quoi que dise le service.
const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);
const SHORTEST: Duration = Duration::from_secs(5 * 60);

/// Le programme que Tuya reconnaît, dans la fiche d'une extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Program {
    client: String,
    schema: String,
}

impl Program {
    /// Les deux noms entrent dans une adresse.
    pub(crate) fn is_valid(&self) -> bool {
        [&self.client, &self.schema].into_iter().all(|name| is_plain(name, |byte| byte == b'_'))
    }

    /// Ce qui le distingue d'un autre.
    pub(crate) fn client(&self) -> &str {
        &self.client
    }

    /// Demande un code QR pour la personne qui a donné ce code d'utilisateur.
    pub(crate) async fn begin(&self, client: Client, door: &Address, user: &str) -> Result<Invitation, LinkError> {
        let user = user.trim().to_owned();
        if user.len() > MAX_USER_CODE || !is_plain(&user, |_| false) {
            return Err(LinkError::UserCode);
        }
        let Self { client: id, schema } = self;
        let url = format!("{door}{LOGIN}?clientid={id}&usercode={user}&schema={schema}");
        let answer = ask(&client, Method::POST, &url).await?;
        let given = answer.result["qrcode"].as_str().filter(|given| answer.success && is_plain(given, is_written));
        let Some(token) = given.map(str::to_owned) else {
            tracing::warn!(code = answer.short_code(), "Tuya n'a pas donné de code QR");
            // Le seul refus que la personne peut corriger.
            return Err(LinkError::UserCode);
        };
        Ok(Invitation { client, door: door.clone(), id: id.clone(), user, token })
    }
}

/// Un nom fait de lettres, de chiffres et de ces autres signes.
fn is_plain(text: &str, other: impl Fn(u8) -> bool) -> bool {
    !text.is_empty() && text.len() <= 256 && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || other(byte))
}

/// Les signes d'un jeton qui peut entrer dans une adresse.
fn is_written(byte: u8) -> bool {
    b"-_.~".contains(&byte)
}

/// Un code QR que personne n'a encore balayé. Il ne s'écrit jamais dans le journal.
pub struct Invitation {
    client: Client,
    door: Address,
    id: String,
    user: String,
    token: String,
}

impl fmt::Debug for Invitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Invitation(…)")
    }
}

impl Invitation {
    /// Ce que porte le code QR.
    pub fn scanned(&self) -> String {
        format!("{SCANNED}{}", self.token)
    }

    /// Le compte, si la personne a donné son accord dans l'application.
    /// Rend ce qui est à garder sur le disque.
    pub async fn check(&self) -> Result<Option<String>, LinkError> {
        #[derive(Deserialize)]
        struct Given {
            access_token: String,
            refresh_token: String,
            expire_time: u64,
            endpoint: String,
        }
        let Self { client, door, id, user, token } = self;
        let url = format!("{door}{LOGIN}/{token}?clientid={id}&usercode={user}");
        let answer = ask(client, Method::GET, &url).await?;
        if !answer.success {
            return Ok(None);
        }
        let given: Given = serde_json::from_value(answer.result).map_err(|_| LinkError::Unreachable)?;
        // Tuya range chaque compte dans une région, qui a son propre serveur.
        let door = Address::try_from(given.endpoint).map_err(|_| LinkError::Unreachable)?;
        let session = Session {
            door,
            client: id.clone(),
            access: given.access_token,
            refresh: given.refresh_token,
            until_ms: until(given.expire_time),
        };
        // Un renouvellement écrit ce jeton dans une adresse.
        let written = session.written().filter(|_| is_plain(&session.refresh, is_written));
        written.map(Some).ok_or(LinkError::Unreachable)
    }
}

fn until(seconds: u64) -> u64 {
    now_ms().saturating_add(seconds.saturating_mul(1000))
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

/// La réponse du service, avant ou après son déchiffrement.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Answer {
    success: bool,
    /// Un nombre ou un mot.
    #[serde(default)]
    code: Value,
    #[serde(default)]
    msg: Value,
    #[serde(default)]
    result: Value,
}

impl Answer {
    fn read(body: &[u8]) -> Option<Self> {
        serde_json::from_slice(body).ok()
    }

    /// Le code d'un refus, assez court pour le journal.
    fn short_code(&self) -> String {
        let code = self.code.as_str().map_or_else(|| self.code.to_string(), str::to_owned);
        code.chars().filter(|one| one.is_ascii_graphic()).take(40).collect()
    }

    /// Le service ne reconnaît plus le jeton.
    fn is_about_identity(&self) -> bool {
        let words = self.msg.as_str().unwrap_or_default().to_ascii_lowercase();
        let known = ["1004", "1010", "1011", "1012"].contains(&self.short_code().as_str());
        !self.success
            && (known || ["sign invalid", "token invalid", "token is expired"].iter().any(|one| words.contains(one)))
    }
}

/// Une demande sans compte.
async fn ask(client: &Client, method: Method, url: &str) -> Result<Answer, LinkError> {
    let url = Url::parse(url).map_err(|_| LinkError::Unreachable)?;
    let request = Prepared::whole(method, url, HeaderMap::new(), Vec::new()).ok_or(LinkError::Unreachable)?;
    let response = request.send(client.clone()).await.map_err(|_| LinkError::Unreachable)?;
    Answer::read(&response.body).ok_or(LinkError::Unreachable)
}

/// Ce qui ouvre un compte, gardé sur le disque de la maison. Il ne s'écrit jamais
/// dans le journal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Session {
    /// Le serveur de la région du compte.
    door: Address,
    client: String,
    access: String,
    refresh: String,
    until_ms: u64,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(…)")
    }
}

/// Le renouvellement n'a pas abouti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenewError {
    /// Le service ne veut plus de ce compte.
    Refused,
    Unreachable,
}

impl Session {
    pub(crate) fn read(written: &str) -> Option<Self> {
        serde_json::from_str(written).ok()
    }

    pub(crate) fn written(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    /// Le jeton sert encore assez longtemps.
    pub(crate) fn is_fresh(&self) -> bool {
        self.until_ms > now_ms().saturating_add(MARGIN_MS)
    }

    /// Demande la suite du compte.
    pub(crate) async fn renewed(&self, client: Client) -> Result<Self, RenewError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Given {
            access_token: String,
            refresh_token: String,
            expire_time: u64,
        }
        let url = Url::parse(&format!("{}/v1.0/m/token/{}", self.door, self.refresh));
        let request = url
            .ok()
            .and_then(|url| Prepared::whole(Method::GET, url, HeaderMap::new(), Vec::new()))
            .ok_or(RenewError::Unreachable)?;
        let (_, answer) = self.exchange(client, request).await.map_err(|_| RenewError::Unreachable)?;
        if answer.is_about_identity() {
            tracing::warn!(code = answer.short_code(), "Tuya ne veut plus d'un compte");
            return Err(RenewError::Refused);
        }
        let given = serde_json::from_value(answer.result).ok().filter(|_| answer.success);
        let Some(Given { access_token, refresh_token, expire_time }) = given else {
            return Err(RenewError::Unreachable);
        };
        if !is_plain(&refresh_token, is_written) {
            return Err(RenewError::Unreachable);
        }
        Ok(Self { access: access_token, refresh: refresh_token, until_ms: until(expire_time), ..self.clone() })
    }

    /// Fait une demande et déchiffre sa réponse.
    async fn exchange(&self, client: Client, asked: Prepared) -> Result<(u16, Answer), types::RequestFailure> {
        const ODD: types::RequestFailure = types::RequestFailure::Unreachable;
        let seal = Seal::new(&self.refresh).ok_or(ODD)?;
        let request = seal.request(self, asked).ok_or(ODD)?;
        let response = request.send(client).await?;
        // Une réponse qui n'est pas de Tuya vient d'une panne.
        let mut answer = Answer::read(&response.body).ok_or(ODD)?;
        if let Some(sealed) = answer.result.as_str().filter(|sealed| answer.success && !sealed.is_empty()) {
            let opened = seal.opened(sealed).ok_or(ODD)?;
            answer.result = serde_json::from_slice(&opened)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&opened).into_owned()));
        }
        Ok((response.status, answer))
    }
}

/// Les clés d'une seule demande.
struct Seal {
    id: String,
    /// Ce qui signe.
    sign: String,
    /// Ce qui chiffre.
    key: LessSafeKey,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn signed(key: &str, text: &str) -> String {
    hex(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), text.as_bytes()).as_ref())
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    SysRng.try_fill_bytes(&mut bytes).ok()?;
    Some(bytes)
}

impl Seal {
    /// Rend `None` si le système ne donne pas de hasard.
    fn new(refresh: &str) -> Option<Self> {
        let all = hex(&random::<16>()?);
        // Écrit comme un UUID.
        let parts = [&all[..8], &all[8..12], &format!("4{}", &all[13..16]), &format!("a{}", &all[17..20]), &all[20..]];
        Self::with(parts.join("-"), refresh)
    }

    fn with(id: String, refresh: &str) -> Option<Self> {
        let sign = hex(&Md5::digest(format!("{id}{refresh}")));
        // Les seize premiers signes du texte, et non ses octets.
        let secret = &signed(&id, &sign)[..16];
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, secret.as_bytes()).ok()?);
        Some(Self { id, sign, key })
    }

    fn sealed(&self, text: &Value) -> Option<String> {
        let nonce = random::<NONCE_LEN>()?;
        let mut bytes = text.to_string().into_bytes();
        self.key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut bytes).ok()?;
        Some(STANDARD.encode(nonce) + &STANDARD.encode(bytes))
    }

    fn opened(&self, sealed: &str) -> Option<Vec<u8>> {
        let mut bytes = STANDARD.decode(sealed).ok()?;
        let (nonce, text) = bytes.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let length = self.key.open_in_place(nonce, Aad::empty(), text).ok()?.len();
        bytes.drain(..NONCE_LEN);
        bytes.truncate(length);
        Some(bytes)
    }

    /// La demande chiffrée et signée, vers la région du compte.
    fn request(&self, session: &Session, asked: Prepared) -> Option<Prepared> {
        let (method, url, body) = asked.take();
        let query: Map<_, _> =
            url.query_pairs().map(|(name, value)| (name.into(), value.into_owned().into())).collect();
        let query = if query.is_empty() { String::new() } else { self.sealed(&Value::Object(query))? };
        let body: Value = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).ok()? };
        let body = if body.is_null() { String::new() } else { self.sealed(&body)? };
        let mut to = Url::parse(session.door.as_str()).ok()?;
        to.set_path(url.path());
        if !query.is_empty() {
            to.query_pairs_mut().append_pair("encdata", &query);
        }
        let time = now_ms().to_string();
        let said = [
            ("x-appkey", "X-appKey", &session.client),
            ("x-requestid", "X-requestId", &self.id),
            ("x-time", "X-time", &time),
            ("x-token", "X-token", &session.access),
        ];
        let list: Vec<_> = said.iter().map(|(_, name, value)| format!("{name}={value}")).collect();
        let sign = signed(&self.sign, &format!("{}{query}{body}", list.join("||")));
        let mut headers = HeaderMap::new();
        for (name, _, value) in said {
            let mut value = HeaderValue::try_from(value).ok()?;
            value.set_sensitive(true);
            headers.insert(HeaderName::from_static(name), value);
        }
        headers.insert("x-sid", HeaderValue::from_static(""));
        headers.insert("x-sign", HeaderValue::try_from(sign).ok()?);
        let mut bytes = Vec::new();
        if !body.is_empty() {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            bytes = json!({"encdata": body}).to_string().into_bytes();
        }
        Prepared::whole(method, to, headers, bytes)
    }
}

impl LinkedAccount {
    /// Fait une demande de l'extension, et lui rend la réponse déchiffrée.
    pub(crate) async fn send_sealed(
        &self,
        client: Client,
        asked: Prepared,
    ) -> Result<types::Response, types::RequestFailure> {
        let (status, answer) = self.exchange(client, asked).await?;
        let body = serde_json::to_vec(&answer).map_err(|_| types::RequestFailure::Unreachable)?;
        if body.len() > MAX_RESPONSE {
            return Err(types::RequestFailure::TooBig);
        }
        Ok(types::Response { status, headers: Vec::new(), body })
    }

    async fn exchange(&self, client: Client, asked: Prepared) -> Result<(u16, Answer), types::RequestFailure> {
        let again = asked.again();
        let session = self.session().await.map_err(|_| types::RequestFailure::Unreachable)?;
        let answer = session.exchange(client.clone(), asked).await?;
        if !answer.1.is_about_identity() {
            return Ok(answer);
        }
        // Refusé avant sa fin : un jeton neuf suffit d'habitude.
        self.session_refused(&session).await;
        let (Some(asked), Ok(session)) = (again, self.session().await) else { return Ok(answer) };
        session.exchange(client, asked).await
    }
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

/// Ce que l'extension veut suivre.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Followed {
    homes: Vec<String>,
    devices: Vec<FollowedDevice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowedDevice {
    id: String,
    /// Ses valeurs sont annoncées par numéros, et non par noms.
    points: bool,
}

impl Topics {
    /// Les sujets à suivre. Un identifiant ne peut pas en désigner d'autres.
    fn filters(&self, asked: &str) -> Option<Vec<SubscribeFilter>> {
        let Followed { homes, devices } = serde_json::from_str(asked).ok()?;
        let fits = |id: &str| id.len() <= MAX_ID && is_plain(id, |_| false);
        if !homes.iter().chain(devices.iter().map(|device| &device.id)).all(|id| fits(id)) {
            return None;
        }
        let homes = homes.iter().map(|id| self.owner_id.sub.replace("{ownerId}", id));
        let devices = devices.iter().map(|FollowedDevice { id, points }| {
            format!("{}/{}", self.dev_id.sub.replace("{devId}", id), if *points { "pen" } else { "sta" })
        });
        Some(homes.chain(devices).map(|topic| SubscribeFilter::new(topic, QoS::AtMostOnce)).collect())
    }
}

/// Un chemin vers les messages de Tuya, avec l'accès que l'hôte a demandé.
pub(crate) struct Live {
    messages: EventLoop,
    client: AsyncClient,
    topics: Topics,
    until: Instant,
}

impl Live {
    /// Demande un accès et prépare la connexion.
    pub(crate) async fn open(
        account: &LinkedAccount,
        client: Client,
        tls: Arc<ClientConfig>,
        asked: Prepared,
    ) -> Result<Self, String> {
        let plain = asked.address.as_str().starts_with("http:");
        let (_, mut url, _) = asked.take();
        if url.path() != LIVE {
            return Err("adresse imprévue".into());
        }
        url.set_query(None);
        let id = random::<16>().ok_or("pas de hasard")?;
        let body = json!({"linkId": format!("genkano.{}", hex(&id))}).to_string().into_bytes();
        let asked = Prepared::whole(Method::POST, url, HeaderMap::new(), body).ok_or("demande illisible")?;
        let (_, answer) = account.exchange(client, asked).await.map_err(|failure| format!("{failure:?}"))?;
        if !answer.success {
            return Err(format!("refus {}", answer.short_code()));
        }
        let access: Access = serde_json::from_value(answer.result).map_err(|_| "accès illisible")?;
        let server = Url::parse(&access.url).map_err(|_| "serveur illisible")?;
        let (Some(host), Some(port)) = (server.host_str(), server.port()) else {
            return Err("serveur illisible".into());
        };
        let secure = match server.scheme() {
            "ssl" | "mqtts" => true,
            // Sans chiffrement dans la maison seulement, comme le compte lui-même.
            "tcp" if plain => false,
            _ => return Err("connexion sans chiffrement".into()),
        };
        // Un nom d'Internet ne mène pas à la maison.
        if !plain && addresses(host, port).await.map_err(|error: io::Error| error.to_string())?.is_empty() {
            return Err("serveur introuvable".into());
        }
        let mut options = MqttOptions::new(access.client_id, host, port);
        options.set_keep_alive(KEEP_ALIVE).set_max_packet_size(MAX_RESPONSE, MAX_RESPONSE);
        options.set_credentials(access.username, access.password);
        if secure {
            options.set_transport(Transport::tls_with_config(TlsConfiguration::Rustls(tls)));
        }
        let (client, mut messages) = AsyncClient::new(options, OUTGOING);
        let mut network = NetworkOptions::new();
        network.set_tcp_nodelay(true);
        network.set_connection_timeout(TIMEOUT.as_secs());
        messages.set_network_options(network);
        let time = Duration::from_secs(access.expire_time).saturating_sub(Duration::from_secs(60));
        let until = Instant::now() + time.clamp(SHORTEST, LONGEST);
        let mut live = Self { messages, client, topics: access.topic, until };
        match timeout(TIMEOUT, live.messages.poll()).await {
            Ok(Ok(Event::Incoming(Packet::ConnAck(_)))) => Ok(live),
            Ok(Ok(_)) => Err("réponse imprévue".into()),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("aucune réponse".into()),
        }
    }

    /// Transmet les messages et suit ce que demande l'extension, jusqu'à la fin. Rend
    /// sa raison.
    pub(crate) async fn listen<F: Future<Output = bool>>(
        self,
        heard: impl Fn(Vec<u8>) -> F,
        mut outgoing: mpsc::Receiver<String>,
    ) -> String {
        let Self { mut messages, client, topics, until } = self;
        let read = async {
            loop {
                match messages.poll().await {
                    Ok(Event::Incoming(Packet::Publish(message))) => {
                        if !heard(message.payload.to_vec()).await {
                            return "arrêt".to_owned();
                        }
                    }
                    Ok(Event::Incoming(Packet::Disconnect)) => return "connexion fermée".into(),
                    Ok(_) => {}
                    Err(error) => return error.to_string(),
                }
            }
        };
        let follow = async {
            while let Some(asked) = outgoing.recv().await {
                let filters = topics.filters(&asked).filter(|filters| !filters.is_empty());
                if let Some(filters) = filters
                    && let Err(error) = client.subscribe_many(filters).await
                {
                    return error.to_string();
                }
            }
            "arrêt".into()
        };
        tokio::select! {
            reason = read => reason,
            reason = follow => reason,
            // L'accès se termine : la connexion suivante en demandera un autre.
            () = sleep_until(until) => "accès terminé".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    /// Les valeurs attendues viennent de la bibliothèque de Tuya.
    #[test]
    fn requests_are_sealed_like_the_library_of_tuya() {
        let seal = Seal::with(ID.into(), "durable").unwrap();
        assert_eq!(seal.sign, "0c6e72bda3e09ddd519195c9c64896cf");
        let sealed = "QUJDREVGR0hKS01OLyTf6rDjYmS1dKh4zZw3Jcpf2tK2QKJzuotadlkPeQ==";
        assert_eq!(seal.opened(sealed).unwrap(), br#"{"homeId":"77"}"#);
        let text = format!("X-appKey=moi||X-requestId={ID}||X-time=1700000000000||X-token=court{sealed}");
        let expected = "3e773414e449d4ac8b415315db70cbb005b1deaec6c1d54e5af2c3f25fb5dd07";
        assert_eq!(signed(&seal.sign, &text), expected);
        assert!(Seal::with(ID.into(), "autre").unwrap().opened(sealed).is_none());
        assert!(seal.opened("").is_none());
    }

    #[test]
    fn a_request_goes_to_the_region_without_its_content() {
        let session = Session {
            door: Address::try_from("https://eu.example.com".to_owned()).unwrap(),
            client: "moi".into(),
            access: "court".into(),
            refresh: "durable".into(),
            until_ms: 0,
        };
        assert_eq!(format!("{session:?}"), "Session(…)");
        assert_eq!(Session::read(&session.written().unwrap()), Some(session.clone()));
        let url = Url::parse("https://api.example.com/v1/appareils?homeId=77").unwrap();
        let asked = Prepared::whole(Method::POST, url, HeaderMap::new(), b"{\"a\":1}".to_vec()).unwrap();
        let seal = Seal::new(&session.refresh).unwrap();
        assert_eq!(seal.id.len(), ID.len());
        let sent = seal.request(&session, asked).unwrap();
        assert_eq!(sent.address.as_str(), "https://eu.example.com");
        let (_, headers) = sent.again().unwrap().parts();
        assert_eq!(headers["x-token"], "court");
        let (_, url, body) = sent.take();
        assert_eq!(url.path(), "/v1/appareils");
        let query = url.query_pairs().find(|(name, _)| name == "encdata").unwrap().1;
        assert_eq!(seal.opened(&query).unwrap(), br#"{"homeId":"77"}"#);
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(seal.opened(body["encdata"].as_str().unwrap()).unwrap(), b"{\"a\":1}");
    }

    #[test]
    fn an_identifier_follows_one_device_only() {
        let sub = |text: &str| Topic { sub: text.into() };
        let topics = Topics { owner_id: sub("owner/{ownerId}"), dev_id: sub("dev/{devId}") };
        let all = topics
            .filters(r#"{"homes":["7"],"devices":[{"id":"a1","points":true},{"id":"b","points":false}]}"#)
            .unwrap();
        let all: Vec<_> = all.iter().map(|filter| filter.path.as_str()).collect();
        assert_eq!(all, ["owner/7", "dev/a1/pen", "dev/b/sta"]);
        for wrong in [r##"{"homes":["#"],"devices":[]}"##, r#"{"homes":["a/b"],"devices":[]}"#, r#"{"homes":[]}"#, ""] {
            assert!(topics.filters(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_dead_session_is_recognised() {
        let about = |code: Value, msg: &str| {
            Answer { success: false, code, msg: msg.into(), result: Value::Null }.is_about_identity()
        };
        assert!(about(json!(1004), "sign invalid"));
        assert!(about(json!("X"), "Sign Invalid"));
        assert!(!about(json!("DEVICE_OFFLINE"), "device is offline"));
    }
}
