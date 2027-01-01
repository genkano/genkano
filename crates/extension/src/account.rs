//! Un compte en ligne relié à une extension. L'hôte mène la connexion, garde les
//! jetons et les ajoute aux demandes : l'extension ne les voit jamais.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use getrandom::SysRng;
use getrandom::rand_core::TryRng;
use reqwest::header::{AUTHORIZATION, HeaderValue, RETRY_AFTER};
use reqwest::{Client, RequestBuilder, StatusCode, Url};
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

use crate::cards::clean;
use crate::form::Form;
use crate::network::{client, public_roots};
use crate::tuya::{Invitation, Program, RenewError, Session};
use crate::{Address, InvalidManifest};

const MAX_SERVICE: usize = 30;
const MAX_TEXT: usize = 300;
/// Un jeton de Microsoft fait quelques kilooctets.
const MAX_ANSWER: usize = 64 * 1024;
/// Une adresse collée porte le code et l'état, et rien d'autre de long.
const MAX_PASTED: usize = 16 * 1024;
/// Un jeton presque fini est remplacé avant de servir.
const MARGIN: Duration = Duration::from_secs(60);
/// Sans durée annoncée, le jeton resservira quelques minutes.
const SHORTEST: Duration = Duration::from_secs(5 * 60);
/// Après trop de demandes, si le service ne dit pas combien de temps attendre.
const PAUSE: Duration = Duration::from_secs(15 * 60);
const LONGEST_PAUSE: Duration = Duration::from_secs(6 * 60 * 60);

/// Un compte en ligne qu'une extension demande : comment s'y connecter, et les seules
/// adresses qui reçoivent son jeton.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawAccount")]
pub struct Account {
    service: String,
    #[serde(flatten)]
    way: Way,
    api: BTreeSet<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<Address>,
}

/// Comment un compte se relie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(crate) enum Way {
    /// La page du service, dans le navigateur de la personne.
    Page(SignInPage),
    /// Ce que la personne écrit dans Genkano.
    Form {
        /// Les champs et les demandes qui les utilisent.
        form: Box<Form>,
    },
    /// Un code QR à balayer avec l'application Smart Life ou Tuya Smart.
    Tuya {
        /// Le programme que Tuya reconnaît.
        tuya: Program,
    },
}

/// Une connexion OAuth 2.0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SignInPage {
    authorize: String,
    token: String,
    client: String,
    scope: String,
    redirect: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccount {
    service: String,
    #[serde(default)]
    authorize: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    redirect: Option<String>,
    #[serde(default)]
    form: Option<Form>,
    #[serde(default)]
    tuya: Option<Program>,
    api: BTreeSet<Address>,
    #[serde(default)]
    stream: Option<Address>,
}

impl TryFrom<RawAccount> for Account {
    type Error = InvalidManifest;

    fn try_from(raw: RawAccount) -> Result<Self, InvalidManifest> {
        let RawAccount { service, authorize, token, client, scope, redirect, form, tuya, api, stream } = raw;
        let way = match (authorize, token, client, scope, redirect, form, tuya) {
            (Some(authorize), Some(token), Some(client), Some(scope), Some(redirect), None, None) => {
                Way::Page(SignInPage { authorize, token, client, scope, redirect }.checked()?)
            }
            (None, None, None, None, None, Some(form), None) => Way::Form { form: Box::new(form) },
            // Un seul serveur donne le code QR, et l'hôte connaît les autres.
            (None, None, None, None, None, None, Some(tuya))
                if tuya.is_valid() && api.len() == 1 && stream.is_none() =>
            {
                Way::Tuya { tuya }
            }
            _ => return Err(InvalidManifest::Account),
        };
        let service = clean(&service);
        let named = (1..=MAX_SERVICE).contains(&service.chars().count());
        // « https://com » ouvrirait presque tout Internet.
        let narrow = stream.as_ref().is_none_or(|stream| stream.as_str().contains('.'));
        if !named || !narrow || api.is_empty() {
            return Err(InvalidManifest::Account);
        }
        Ok(Self { service, way, api, stream })
    }
}

impl SignInPage {
    fn checked(self) -> Result<Self, InvalidManifest> {
        let written = [&self.client, &self.scope]
            .into_iter()
            .all(|text| (1..=MAX_TEXT).contains(&text.len()) && text.chars().all(|c| c.is_ascii_graphic() || c == ' '));
        let pages = [&self.authorize, &self.token, &self.redirect].into_iter().all(|url| page(url).is_some());
        if written && pages { Ok(self) } else { Err(InvalidManifest::Account) }
    }
}

/// Une adresse complète, aussi sûre que celles de la fiche.
pub(crate) fn page(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok().filter(|url| text.len() <= MAX_TEXT && url.fragment().is_none())?;
    let bare = url.username().is_empty() && url.password().is_none();
    Address::try_from(url.origin().ascii_serialization()).ok().filter(|_| bare).map(|_| url)
}

impl Account {
    /// Le nom du service, à montrer à la personne.
    pub fn service(&self) -> &str {
        &self.service
    }

    /// Les seules adresses qui reçoivent le jeton.
    pub fn api(&self) -> &BTreeSet<Address> {
        &self.api
    }

    /// Le serveur et ses sous-domaines où garder une connexion ouverte. Ils ne
    /// reçoivent pas le jeton.
    pub fn stream(&self) -> Option<&Address> {
        self.stream.as_ref()
    }

    /// Ce qui reconnaît un compte : un jeton donné à un service ne part jamais
    /// vers un autre, même si la fiche change.
    pub fn issuer(&self) -> String {
        match &self.way {
            Way::Page(page) => format!("{} {}", page.token, page.client),
            Way::Form { form } => form.issuer().to_owned(),
            Way::Tuya { tuya } => format!("tuya {}", tuya.client()),
        }
    }

    /// Commence une connexion par la page du service. Rend `None` si le compte se relie
    /// autrement, ou si le système ne donne pas de hasard.
    pub fn begin(&self) -> Option<Linking> {
        let Way::Page(page) = &self.way else { return None };
        let (state, verifier) = (random()?, random()?);
        let challenge = URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()));
        let mut url = Url::parse(&page.authorize).ok()?;
        url.query_pairs_mut()
            .append_pair("client_id", &page.client)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &page.redirect)
            .append_pair("scope", &page.scope)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Some(Linking { account: self.clone(), page: page.clone(), url: url.into(), state, verifier })
    }

    /// Ce compte se relie avec ce que la personne écrit dans Genkano.
    pub fn is_form(&self) -> bool {
        matches!(self.way, Way::Form { .. })
    }

    /// Ce compte se relie avec un code QR, et l'hôte chiffre ses demandes.
    pub fn is_scanned(&self) -> bool {
        matches!(self.way, Way::Tuya { .. })
    }

    /// Demande le code QR que la personne balaiera, avec le code que montre son
    /// application.
    pub async fn invite(&self, user: &str) -> Result<Invitation, LinkError> {
        let (Way::Tuya { tuya }, Some(door)) = (&self.way, self.api.first()) else {
            return Err(LinkError::Unreadable);
        };
        let client = client(public_roots()).map_err(|_| LinkError::Unreachable)?;
        tuya.begin(client, door, user).await
    }

    /// Relie le compte avec ce que la personne a écrit, oublié ensuite.
    pub async fn sign_in(&self, written: &BTreeMap<String, String>) -> Result<Tokens, LinkError> {
        let Way::Form { form } = &self.way else { return Err(LinkError::Unreadable) };
        let client = client(public_roots()).map_err(|_| LinkError::Unreachable)?;
        form.sign_in(&client, written).await
    }
}

/// 32 octets, écrits comme le demande PKCE.
fn random() -> Option<String> {
    let mut bytes = [0; 32];
    SysRng.try_fill_bytes(&mut bytes).ok()?;
    Some(URL_SAFE_NO_PAD.encode(bytes))
}

/// Le compte n'a pas été relié.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LinkError {
    /// Ce n'est pas l'adresse de la page finale.
    #[error("Ce n'est pas l'adresse de la dernière page. Copie-la en entier, du début à la fin.")]
    Unreadable,
    /// L'adresse vient d'une autre connexion.
    #[error("Cette adresse vient d'une autre connexion. Ouvre de nouveau la page du service, puis colle la nouvelle.")]
    Stale,
    /// La personne ou le service a refusé.
    #[error("Le service a refusé la connexion. Recommence du début.")]
    Refused,
    /// Le service refuse ce que la personne a écrit.
    #[error("Le service refuse ces informations. Vérifie-les une par une, puis recommence.")]
    Denied,
    /// Le service ne connaît pas le code que montre l'application.
    #[error("Ce code n'est pas reconnu. Recopie celui que montre l'application, ou demandes-y un nouveau code.")]
    UserCode,
    /// Le compte demande un second facteur.
    #[error("Ce compte demande aussi un code de vérification, que Genkano ne sait pas encore donner à ce service.")]
    CodeNeeded,
    /// Trop d'essais.
    #[error("Le service a reçu trop d'essais. Attends une quinzaine de minutes, puis recommence.")]
    TooMany,
    /// Le service ne répond pas.
    #[error("Le service ne répond pas. Vérifie la connexion à Internet, ou réessaie plus tard.")]
    Unreachable,
}

/// Une connexion commencée, que la personne finit dans son navigateur.
pub struct Linking {
    account: Account,
    page: SignInPage,
    url: String,
    state: String,
    verifier: String,
}

impl fmt::Debug for Linking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Linking(…)")
    }
}

impl Linking {
    /// La page à ouvrir.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Le compte demandé.
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// Finit la connexion avec l'adresse de la dernière page.
    pub async fn finish(&self, address: &str) -> Result<Tokens, LinkError> {
        let code = self.code(address)?;
        let SignInPage { token, client: id, redirect, .. } = &self.page;
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", id),
            ("code", &code),
            ("redirect_uri", redirect),
            ("code_verifier", &self.verifier),
        ];
        let client = client(public_roots()).map_err(|_| LinkError::Unreachable)?;
        let tokens = ask(&client, token, &form).await.map_err(|failure| match failure {
            AskError::Refused => LinkError::Refused,
            AskError::TooMany(_) => LinkError::TooMany,
            AskError::Unreachable => LinkError::Unreachable,
        })?;
        // Sans jeton durable, la maison perdrait le compte dans l'heure.
        if tokens.refresh.is_some() { Ok(tokens) } else { Err(LinkError::Refused) }
    }

    /// Le code que porte l'adresse. Le site de retour peut l'avoir renvoyé ailleurs,
    /// comme vers le Home Assistant de la personne : seul l'état prouve que c'est
    /// bien cette connexion.
    fn code(&self, address: &str) -> Result<String, LinkError> {
        let url = Url::parse(address.trim()).ok().filter(|_| address.len() <= MAX_PASTED);
        let url = url.ok_or(LinkError::Unreadable)?;
        let read = |url: &Url| -> BTreeMap<_, _> { url.query_pairs().into_owned().collect() };
        let mut answer = read(&url);
        // Le site de Home Assistant garde parfois toute la réponse pour plus tard, dans
        // « redirect », pendant qu'il demande où se trouve la maison.
        if let Some(later) = answer.get("redirect").and_then(|later| url.join(later).ok()) {
            answer = read(&later);
        }
        if answer.get("state").ok_or(LinkError::Unreadable)? != &self.state {
            return Err(LinkError::Stale);
        }
        if answer.contains_key("error") {
            return Err(LinkError::Refused);
        }
        answer.remove("code").ok_or(LinkError::Unreadable)
    }
}

/// Un jeton de courte durée, tel que le service l'a donné. Il ne s'écrit jamais dans le
/// journal.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Access(String);

impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Access(…)")
    }
}

impl Access {
    /// Refuse ce qui couperait un en-tête ou un texte JSON en deux.
    pub(crate) fn new(text: &str) -> Option<Self> {
        let whole = !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic() && !"\"\\{}".contains(c));
        whole.then(|| Self(text.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Les jetons d'un compte. Ils ne s'écrivent jamais dans le journal.
#[derive(Clone)]
pub struct Tokens {
    access: Access,
    until: Instant,
    refresh: Option<String>,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tokens(…)")
    }
}

impl Tokens {
    pub(crate) fn new(access: &str, refresh: Option<&str>, time: Duration) -> Option<Self> {
        let refresh = refresh.map(str::to_owned);
        Some(Self { access: Access::new(access)?, until: Instant::now() + time, refresh })
    }

    /// Le jeton durable, à garder sur le disque de la maison.
    pub fn refresh(&self) -> Option<&str> {
        self.refresh.as_deref()
    }
}

#[derive(Deserialize)]
struct Given {
    access_token: String,
    /// Un nombre, ou parfois le même nombre dans un texte.
    #[serde(default)]
    expires_in: serde_json::Value,
    #[serde(default)]
    refresh_token: Option<String>,
}

impl Given {
    fn tokens(self) -> Option<Tokens> {
        let Self { access_token, expires_in, refresh_token } = self;
        let seconds = expires_in.as_u64().or_else(|| expires_in.as_str()?.parse().ok());
        let time = seconds.map_or(SHORTEST, |seconds| Duration::from_secs(seconds.min(24 * 60 * 60)));
        Tokens::new(&access_token, refresh_token.as_deref(), time)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskError {
    /// Le service ne veut plus de ce compte.
    Refused,
    /// Trop de demandes : rien ne sert de recommencer avant ce temps.
    TooMany(Duration),
    Unreachable,
}

/// Envoie une demande de connexion et lit sa réponse. Ni l'une ni l'autre ne s'écrivent
/// dans le journal.
pub(crate) async fn exchange(request: RequestBuilder) -> Result<(StatusCode, Vec<u8>), AskError> {
    let unreachable = |error: reqwest::Error| {
        tracing::debug!(error = %error.without_url(), "service d'un compte injoignable");
        AskError::Unreachable
    };
    let mut response = request.send().await.map_err(unreachable)?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        let asked = response.headers().get(RETRY_AFTER).and_then(|time| time.to_str().ok()?.parse().ok());
        let time = asked.map_or(PAUSE, Duration::from_secs).clamp(MARGIN, LONGEST_PAUSE);
        tracing::warn!(?time, "le service d'un compte demande d'attendre");
        return Err(AskError::TooMany(time));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        if body.len() + chunk.len() > MAX_ANSWER {
            return Err(AskError::Unreachable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

/// Demande des jetons. Ni la demande ni la réponse ne s'écrivent dans le journal.
async fn ask(client: &Client, url: &str, form: &[(&str, &str)]) -> Result<Tokens, AskError> {
    let body = form.iter().fold(String::new(), |body, (name, value)| {
        let and = if body.is_empty() { "" } else { "&" };
        format!("{body}{and}{name}={}", encoded(value))
    });
    let request = client.post(url).header("content-type", "application/x-www-form-urlencoded").body(body);
    let (status, body) = exchange(request).await?;
    // Une panne du service n'est pas un refus : le compte reste relié.
    if matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) {
        #[derive(Deserialize)]
        struct Reason {
            error: String,
        }
        let reason = serde_json::from_slice::<Reason>(&body).map(|reason| reason.error).unwrap_or_default();
        tracing::warn!(reason = clean(&reason), "le service d'un compte refuse la connexion");
        return Err(AskError::Refused);
    }
    if !status.is_success() {
        tracing::warn!(%status, "le service d'un compte est en panne");
        return Err(AskError::Unreachable);
    }
    let given: Given = serde_json::from_slice(&body).map_err(|_| AskError::Unreachable)?;
    given.tokens().ok_or(AskError::Unreachable)
}

/// Un texte écrit dans un formulaire.
fn encoded(text: &str) -> String {
    text.bytes().fold(String::new(), |mut written, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            written.push(byte.into());
        } else {
            written.push_str(&format!("%{byte:02X}"));
        }
        written
    })
}

/// Garde les jetons durables sur le disque de la maison.
pub trait Keeper: Send + Sync + 'static {
    /// Remplace ce jeton par le suivant, ou par rien si le service n'en veut plus.
    /// Un jeton déjà remplacé autrement ne change rien.
    fn keep(&self, old: String, new: Option<String>) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// Un compte relié. Il reste le même quand l'extension redémarre : un
/// renouvellement en cours ne se perd pas.
#[derive(Clone)]
pub struct LinkedAccount(Arc<Inner>);

struct Inner {
    account: Account,
    client: Client,
    keeper: Arc<dyn Keeper>,
    /// Un seul renouvellement à la fois : le jeton durable change à chacun.
    held: Mutex<Held>,
    expired: watch::Sender<bool>,
}

#[derive(Default)]
struct Held {
    access: Option<(Access, Instant)>,
    refresh: Option<String>,
    /// Le service a demandé d'attendre jusque-là.
    paused: Option<Instant>,
    /// Le service a refusé la session, avant sa fin.
    stale: bool,
}

/// Le jeton n'a pas pu être obtenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoToken;

impl LinkedAccount {
    /// Reprend un compte déjà relié, avec son jeton durable. Sans lui, le compte est
    /// à relier de nouveau.
    pub fn known(account: Account, refresh: Option<String>, keeper: Arc<dyn Keeper>) -> Option<Self> {
        let expired = watch::Sender::new(refresh.is_none());
        let held = Mutex::new(Held { refresh, ..Held::default() });
        let client = client(public_roots()).ok()?;
        Some(Self(Arc::new(Inner { account, client, keeper, held, expired })))
    }

    /// Le service ne veut plus de ce compte : une personne doit le relier.
    pub fn is_expired(&self) -> bool {
        *self.0.expired.borrow()
    }

    /// Ce compte est celui que cette fiche demande.
    pub fn suits(&self, account: &Account) -> bool {
        self.0.account == *account
    }

    /// Le jeton à ajouter à une demande, renouvelé s'il est presque fini.
    pub(crate) async fn access(&self) -> Result<Access, NoToken> {
        // Une tâche à part : abandonner la demande n'abandonne pas le nouveau jeton.
        let inner = Arc::clone(&self.0);
        tokio::spawn(async move { inner.access().await }).await.unwrap_or(Err(NoToken))
    }

    /// Met le jeton dans une demande, à la place prévue par le service.
    pub(crate) fn sign(&self, access: &Access, request: &mut reqwest::Request) -> Result<(), NoToken> {
        match &self.0.account.way {
            Way::Page(_) => {
                let mut value = HeaderValue::try_from(format!("Bearer {}", access.as_str())).map_err(|_| NoToken)?;
                value.set_sensitive(true);
                request.headers_mut().insert(AUTHORIZATION, value);
                Ok(())
            }
            Way::Form { form } => form.sign(access, request).ok_or(NoToken),
            // La demande entière se chiffre : voir `send_sealed`.
            Way::Tuya { .. } => Err(NoToken),
        }
    }

    /// Cette réponse dit que le jeton ne vaut plus.
    pub(crate) fn rejects(&self, status: u16, body: &[u8]) -> bool {
        let refused = status == StatusCode::UNAUTHORIZED.as_u16();
        refused || matches!(&self.0.account.way, Way::Form { form } if form.rejects(body))
    }

    /// Ce qui chiffre les demandes d'un compte Tuya, renouvelé s'il est presque fini.
    pub(crate) async fn session(&self) -> Result<Session, NoToken> {
        let inner = Arc::clone(&self.0);
        tokio::spawn(async move { inner.session().await }).await.unwrap_or(Err(NoToken))
    }

    /// Le service a refusé cette session : la prochaine sera neuve.
    pub(crate) async fn session_refused(&self, session: &Session) {
        let mut held = self.0.held.lock().await;
        if held.refresh == session.written() {
            held.stale = true;
        }
    }

    /// L'hôte chiffre les demandes de ce compte.
    pub(crate) fn is_sealed(&self) -> bool {
        self.0.account.is_scanned()
    }

    /// Le service a refusé ce jeton : le prochain sera neuf.
    pub(crate) async fn refused(&self, access: &Access) {
        let mut held = self.0.held.lock().await;
        if held.access.as_ref().is_some_and(|(known, _)| known == access) {
            held.access = None;
        }
    }
}

impl Inner {
    async fn renewed(&self, old: &str) -> Result<Tokens, AskError> {
        let SignInPage { token, client, scope, redirect, .. } = match &self.account.way {
            Way::Page(page) => page,
            Way::Form { form } => return form.renew(&self.client, old).await,
            Way::Tuya { .. } => return Err(AskError::Unreachable),
        };
        let form = [
            ("grant_type", "refresh_token"),
            ("client_id", client),
            ("refresh_token", old),
            ("scope", scope),
            ("redirect_uri", redirect),
        ];
        ask(&self.client, token, &form).await
    }

    async fn access(&self) -> Result<Access, NoToken> {
        let mut held = self.held.lock().await;
        if let Some((access, until)) = &held.access
            && *until > Instant::now() + MARGIN
        {
            return Ok(access.clone());
        }
        if held.paused.is_some_and(|until| until > Instant::now()) {
            return Err(NoToken);
        }
        let old = held.refresh.clone().ok_or(NoToken)?;
        match self.renewed(&old).await {
            Ok(Tokens { access, until, refresh }) => {
                if let Some(new) = refresh.filter(|new| *new != old) {
                    self.keeper.keep(old, Some(new.clone())).await;
                    held.refresh = Some(new);
                }
                // Un jeton plus court que la marge sert au moins cette fois.
                held.access = Some((access.clone(), until));
                Ok(access)
            }
            Err(AskError::Unreachable) => Err(NoToken),
            Err(AskError::TooMany(time)) => {
                held.paused = Some(Instant::now() + time);
                Err(NoToken)
            }
            Err(AskError::Refused) => Err(self.give_up(&mut held, old).await),
        }
    }

    /// Le service ne veut plus de ce compte.
    async fn give_up(&self, held: &mut Held, old: String) -> NoToken {
        self.keeper.keep(old, None).await;
        *held = Held::default();
        self.expired.send_replace(true);
        NoToken
    }

    async fn session(&self) -> Result<Session, NoToken> {
        let mut held = self.held.lock().await;
        let old = held.refresh.clone().ok_or(NoToken)?;
        let Some(session) = Session::read(&old) else { return Err(self.give_up(&mut held, old).await) };
        if session.is_fresh() && !held.stale {
            return Ok(session);
        }
        match session.renewed(self.client.clone()).await {
            Ok(session) => {
                let new = session.written().ok_or(NoToken)?;
                self.keeper.keep(old, Some(new.clone())).await;
                *held = Held { refresh: Some(new), ..Held::default() };
                Ok(session)
            }
            Err(RenewError::Unreachable) => Err(NoToken),
            Err(RenewError::Refused) => Err(self.give_up(&mut held, old).await),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as Lock;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;

    fn written(server: &str) -> serde_json::Value {
        serde_json::json!({
            "service": "Essai", "authorize": format!("{server}/authorize?p=1"), "token": format!("{server}/token"),
            "client": "moi", "scope": "openid tout", "redirect": "https://retour.example/fin",
            "api": ["https://api.example.com"], "stream": "https://live.example.com",
        })
    }

    fn account(server: &str) -> Account {
        serde_json::from_value(written(server)).unwrap()
    }

    #[test]
    fn an_account_is_checked() {
        let with = |name: &str, value: serde_json::Value| {
            let mut written = written("https://id.example.com");
            written[name] = value;
            serde_json::from_value::<Account>(written)
        };
        assert!(with("service", "Hilo".into()).is_ok());
        for (name, wrong) in [
            ("service", ""),
            ("service", "Un nom de service beaucoup trop long"),
            ("authorize", "http://id.example.com/a"),
            ("token", "https://moi@id.example.com/a"),
            ("token", "id.example.com"),
            ("client", ""),
            ("scope", "a\nb"),
            ("redirect", "com.exemple://retour"),
            ("stream", "https://localhost"),
            ("inconnu", "a"),
        ] {
            assert!(with(name, wrong.into()).is_err(), "{name} {wrong}");
        }
        assert!(with("api", serde_json::json!([])).is_err());
    }

    #[test]
    fn only_the_page_of_this_connection_is_read() {
        let linking = account("https://id.example.com").begin().unwrap();
        let url = Url::parse(linking.url()).unwrap();
        let asked: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!((asked["p"].as_str(), asked["redirect_uri"].as_str()), ("1", "https://retour.example/fin"));
        assert_eq!(asked["code_challenge"], URL_SAFE_NO_PAD.encode(digest(&SHA256, linking.verifier.as_bytes())));
        let state = &asked["state"];
        // Le site de retour a pu renvoyer vers la maison de la personne.
        let code = |text: &str| linking.code(text);
        assert_eq!(code(&format!(" http://ha.local:8123/retour?state={state}&code=a%2Fb ")).unwrap(), "a/b");
        let later = format!(
            "https://my.home-assistant.io/redirect/_change/?redirect=oauth%2F%3Fcode%3Da%252Fb%26state%3D{state}"
        );
        assert_eq!(code(&later).unwrap(), "a/b");
        assert_eq!(code("https://retour.example/fin?code=a&state=autre"), Err(LinkError::Stale));
        assert_eq!(code(&format!("https://retour.example/fin?state={state}&error=x")), Err(LinkError::Refused));
        for wrong in [&format!("https://retour.example/fin?state={state}"), "https://retour.example/fin", "code=a", ""]
        {
            assert_eq!(code(wrong), Err(LinkError::Unreadable), "{wrong}");
        }
        assert_eq!(format!("{linking:?}"), "Linking(…)");
    }

    /// Un service qui répond tour à tour, et raconte ce qu'il reçoit.
    async fn service(answers: Vec<(u16, &'static str)>) -> (String, mpsc::UnboundedReceiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (heard, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = String::new();
                while !request.contains("client_id=") {
                    let mut part = [0; 4096];
                    let read = stream.read(&mut part).await.unwrap();
                    request.push_str(std::str::from_utf8(&part[..read]).unwrap());
                }
                let length = body.len();
                let answer =
                    format!("HTTP/1.1 {status} X\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}");
                stream.write_all(answer.as_bytes()).await.unwrap();
                heard.send(request.split_once("\r\n\r\n").unwrap().1.to_owned()).unwrap();
            }
        });
        (address, received)
    }

    /// Ce qui a été écrit sur le disque.
    #[derive(Default)]
    struct Disk(Lock<Vec<(String, Option<String>)>>);

    impl Keeper for Arc<Disk> {
        fn keep(&self, old: String, new: Option<String>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
            self.0.lock().unwrap().push((old, new));
            Box::pin(async {})
        }
    }

    #[tokio::test]
    async fn a_code_becomes_tokens() {
        let good = r#"{"access_token":"un","expires_in":"3600","refresh_token":"long"}"#;
        let short = r#"{"access_token":"un","expires_in":3600}"#;
        let (server, mut heard) = service(vec![(200, good), (200, short), (400, r#"{"error":"invalid_grant"}"#)]).await;
        let linking = account(&server).begin().unwrap();
        let page = format!("https://retour.example/fin?code=le+code&state={}", linking.state);
        let tokens = linking.finish(&page).await.unwrap();
        assert_eq!((tokens.refresh(), &tokens.access), (Some("long"), &Access("un".into())));
        let form = heard.recv().await.unwrap();
        assert!(form.contains("code=le%20code&redirect_uri=https%3A%2F%2Fretour.example%2Ffin&code_verifier="));
        assert_eq!(linking.finish(&page).await.unwrap_err(), LinkError::Refused);
        assert_eq!(linking.finish(&page).await.unwrap_err(), LinkError::Refused);
        assert_eq!(linking.finish(&page).await.unwrap_err(), LinkError::Unreachable);
    }

    #[tokio::test]
    async fn a_token_is_renewed_when_needed_and_kept() {
        let (server, mut heard) = service(vec![
            (200, r#"{"access_token":"un","expires_in":3600,"refresh_token":"b"}"#),
            (503, "en panne"),
            (200, r#"{"access_token":"deux","expires_in":30}"#),
            (200, r#"{"access_token":"trois","expires_in":3600}"#),
            (400, r#"{"error":"invalid_grant"}"#),
        ])
        .await;
        let disk = Arc::new(Disk::default());
        let linked = LinkedAccount::known(account(&server), Some("a".into()), Arc::new(Arc::clone(&disk))).unwrap();
        let (one, two) = tokio::join!(linked.access(), linked.access());
        assert_eq!((one.unwrap(), two.unwrap()), (Access("un".into()), Access("un".into())));
        assert!(heard.recv().await.unwrap().contains("refresh_token=a&scope=openid%20tout"));

        // Un autre jeton refusé ne remplace pas celui-ci.
        linked.refused(&Access("vieux".into())).await;
        assert_eq!(linked.access().await.unwrap(), Access("un".into()));
        linked.refused(&Access("un".into())).await;
        // Une panne ne perd pas le compte.
        assert_eq!(linked.access().await, Err(NoToken));
        assert!(!linked.is_expired());
        assert_eq!(linked.access().await.unwrap(), Access("deux".into()));
        // Trop court pour resservir.
        assert_eq!(linked.access().await.unwrap(), Access("trois".into()));
        assert_eq!(*disk.0.lock().unwrap(), [("a".into(), Some("b".into()))]);

        linked.refused(&Access("trois".into())).await;
        assert_eq!(linked.access().await, Err(NoToken));
        assert!(linked.is_expired());
        assert_eq!(disk.0.lock().unwrap().last(), Some(&("b".into(), None)));
        assert_eq!(linked.access().await, Err(NoToken));
    }
}
