//! L'interface web et sa connexion en direct, version 1.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as UrlPath, Query, Request as HttpRequest, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post, put};
use axum::{Extension as Known, Router};
use genkano_extension::{CardId, ExposureError, ExtensionId, LinkError, MAX_PROGRAM, Phrases, Settings, at_home};
use genkano_link::{Code, Reading, Request, RequestError};
use genkano_model::{Capability, Command, DeviceId, Plan};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::{Instant, interval, timeout};
use tower_http::services::{ServeDir, ServeFile};

use crate::accounts::{Account, AccountError, Accounts, NewAccount, Place, Role, Token};
use crate::automations::ChangeRefused;
use crate::backups::{BackupError, BackupId, Backups, Kind};
use crate::boards::{Asker, BoardRefused};
use crate::cameras;
use crate::details::Details;
use crate::esphome::BoardRefused as EsphomeRefused;
use crate::extensions::ExtensionRefused;
use crate::history::{Period, now_s, recorded};
use crate::hub::{HideRefused, Hub, PlanRefused, Source, alive, rejected};
use crate::logs::Logs;
use crate::online::{AccountRefused, Begun, Finished};
use crate::peers::PeerRefused;
use crate::store::{Store, StoreError};
use crate::tunnel::{Remote, RemoteRefused, Wanted as WantedName};
use crate::updates::{UpdateError, Updates, Wanted as WantedVersion};

const COOKIE: &str = "genkano_session";
/// Le nom d'avant, encore lu : personne n'est déconnecté par le changement de nom.
const OLD_COOKIE: &str = "rusty_home_session";
/// La durée la plus longue que les navigateurs acceptent : 400 jours. Le serveur
/// ferme lui-même une session inutilisée.
const COOKIE_AGE: u32 = 400 * 24 * 60 * 60;
/// Une commande tient largement dans cette taille.
const MAX_REQUEST: usize = 4 * 1024;
pub(crate) const PING: Duration = Duration::from_secs(10);
/// Sans aucun message pendant ce temps, l'interface est partie.
pub(crate) const SILENCE: Duration = Duration::from_secs(50);
const SEND: Duration = Duration::from_secs(10);

/// Une commande venue de l'interface.
#[derive(Deserialize)]
struct DeviceCommand {
    device: DeviceId,
    #[serde(flatten)]
    command: Command,
}

/// Un réglage décrit par une extension, changé dans l'interface.
#[derive(Deserialize)]
struct Adjusted {
    device: DeviceId,
    control: String,
    /// Absente pour un bouton.
    #[serde(default)]
    value: Option<Reading>,
}

/// Un plan dessiné dans l'interface.
#[derive(Deserialize)]
struct NewPlan {
    /// Le numéro du plan modifié.
    revision: u32,
    #[serde(flatten)]
    plan: Plan,
}

/// Ce que l'interface peut atteindre.
#[derive(Clone)]
pub struct Api {
    /// L'état de la maison.
    pub hub: Arc<Hub>,
    /// Les comptes. Une maison simulée n'en a pas : elle est ouverte à tous.
    pub accounts: Option<Arc<Accounts>>,
    /// Les copies de la maison. Une maison simulée n'en a pas.
    pub backups: Option<Arc<Backups>>,
    /// Les mises à jour de Genkano.
    pub updates: Arc<Updates>,
    /// Les messages de Genkano et de ses extensions.
    pub logs: Logs,
    /// L'accès depuis Internet. Une maison simulée n'en a pas.
    pub remote: Option<Arc<Remote>>,
    /// La connexion est chiffrée.
    pub encrypted: bool,
}

/// Dit d'où vient une demande, selon la porte où elle arrive.
type Recognize = fn(&HttpRequest) -> Caller;

/// D'où vient une demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Caller {
    /// À qui compter les essais ratés.
    address: IpAddr,
    /// Hors de la maison, il faut un second facteur.
    outside: bool,
}

impl Caller {
    /// Ce qui change les accès se fait de la maison : une session volée au loin
    /// ne peut pas s'ouvrir une autre porte.
    fn home(self) -> Result<Self, Refused> {
        if self.outside {
            return Err(Refused(
                StatusCode::FORBIDDEN,
                "Cela se change seulement depuis le réseau de la maison.".into(),
            ));
        }
        Ok(self)
    }

    /// Un visiteur arrivé par le port du serveur. Un relais placé devant annonce
    /// le vrai visiteur : cela ne peut que l'éloigner de la maison.
    fn direct(peer: IpAddr, headers: &HeaderMap) -> Self {
        let relayed = ["cf-connecting-ip", "cf-ray"].iter().any(|name| headers.contains_key(*name));
        let forwarded = headers.get_all("x-forwarded-for").iter().next_back().is_some_and(|value| {
            let last = value.to_str().ok().and_then(|text| text.rsplit(',').next()?.trim().parse().ok());
            !last.is_some_and(at_home)
        });
        // La forme normalisée, que peu de relais écrivent, n'est pas lue : le doute éloigne.
        let outside = relayed || forwarded || headers.contains_key(header::FORWARDED) || !at_home(peer);
        Self { address: peer, outside }
    }

    /// Un visiteur arrivé par le tunnel : Cloudflare écrit son adresse.
    fn tunnelled(headers: &HeaderMap) -> Self {
        let address = headers.get("cf-connecting-ip").and_then(|value| value.to_str().ok()?.trim().parse().ok());
        Self { address: address.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)), outside: true }
    }
}

/// Les adresses du serveur. `interface` est le dossier de l'interface compilée.
///
/// Le service doit connaître l'adresse des visiteurs, avec
/// `into_make_service_with_connect_info::<SocketAddr>()`.
pub fn router(api: Api, interface: &Path) -> Router {
    let from = |request: &HttpRequest| {
        // Sans adresse connue, le doute éloigne.
        let peer = request.extensions().get().map(|ConnectInfo::<SocketAddr>(peer)| peer.ip());
        Caller::direct(peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)), request.headers())
    };
    served(api, interface, from)
}

/// Les mêmes adresses, pour les visiteurs venus d'Internet par le tunnel.
/// Cloudflare chiffre leur connexion.
pub fn outside_router(api: Api, interface: &Path) -> Router {
    let api = Api { encrypted: true, ..api };
    served(api, interface, |request| Caller::tunnelled(request.headers())).layer(middleware::from_fn(encrypted_only))
}

fn served(api: Api, interface: &Path, from: Recognize) -> Router {
    let routes = Router::new()
        .route("/live", get(live))
        .route("/devices/{id}/live", get(watch_camera))
        .route("/devices/hidden", put(hide_devices))
        .route("/devices/{id}/details", put(conceal_details))
        .route("/plan", put(save_plan))
        .route("/history", get(history))
        .route("/network", put(open_network))
        .route("/network/{address}", put(rename_node).delete(remove_node))
        .route("/matter", post(add_matter))
        .route("/matter/{address}", put(rename_matter).delete(remove_matter))
        .route("/esphome", post(add_esphome))
        .route("/esphome/found", get(find_esphome))
        .route("/esphome/{address}", delete(remove_esphome))
        .route("/esphome/{address}/links", put(link_esphome))
        .route("/automations", get(list_automations).post(add_automation))
        .route("/automations/{id}", put(change_automation).delete(remove_automation))
        .route("/automations/trial", post(play_automation))
        .route("/automations/{id}/traces", get(list_traces))
        .route("/scenes", get(list_scenes).post(add_scene))
        .route("/scenes/{id}", put(change_scene).delete(remove_scene))
        .route("/scenes/{id}/run", post(run_scene))
        .route("/boards", get(list_boards).post(add_board))
        .route("/boards/{id}", put(change_board).delete(remove_board))
        .route("/extensions", get(list_extensions).post(install_extension))
        .route("/extensions/{id}", put(choose_extension).delete(remove_extension))
        .route("/extensions/{id}/account", post(begin_account).put(finish_account).delete(unlink_account))
        .route("/extensions/{id}/account/linking", delete(cancel_account))
        .route("/extensions/{id}/peers", post(add_peer))
        .route("/extensions/{id}/peers/found", get(find_peers))
        .route("/extensions/{id}/peers/{peer}", delete(remove_peer))
        .route("/extensions/{id}/peers/{peer}/code", put(pair_peer))
        .route("/phrases/{language}", get(extension_phrases))
        .route("/store", get(known_offers))
        .route("/store/published", get(published_offers))
        .route("/store/{id}", post(install_offer))
        .route("/extensions/{id}/cards/{card}/{button}", post(tap_card))
        .route("/extensions/{id}/screens/{screen}", get(visit_screen))
        .route("/backups", get(list_backups).post(create_backup))
        .route("/backups/import", post(import_backup))
        .route("/backups/{id}", get(download_backup).delete(remove_backup))
        .route("/backups/{id}/restore", post(restore_backup))
        .route("/updates", get(installed_version).post(change_version))
        .route("/updates/published", get(published_version))
        .route("/updates/log", get(change_log))
        .route("/logs", get(logs))
        .route("/place", get(get_place).put(set_place))
        .route("/theme", put(set_theme))
        .route("/presence", get(get_presence).put(set_presence))
        .route("/session", get(session).post(log_in).delete(log_out))
        .route("/setup", post(set_up))
        .route("/password", put(change_password))
        .route("/second-factor", post(begin_pairing).put(finish_pairing).delete(remove_factor))
        .route("/remote", get(remote).put(open_remote).delete(close_remote))
        .route("/accounts", get(list_accounts).post(create_account))
        .route("/accounts/{id}", delete(delete_account))
        .route("/{*path}", any(StatusCode::NOT_FOUND))
        .layer(middleware::from_fn_with_state((api.clone(), from), recognize))
        .layer(middleware::from_fn(same_origin_only))
        .with_state(api);
    Router::new()
        .nest("/api/v1", routes)
        .route("/api/{*path}", any(StatusCode::NOT_FOUND))
        .fallback_service(ServeDir::new(interface))
        .layer(middleware::map_response(protect))
}

/// Aucun autre site ne montre l'interface dans un cadre, où un clic pourrait
/// être détourné. Le reste de la politique est écrit dans chaque page (voir
/// `ui/vite.config.ts`).
async fn protect(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Une demande refusée, avec l'explication à montrer.
struct Refused(StatusCode, String);

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

impl From<AccountError> for Refused {
    fn from(error: AccountError) -> Self {
        let status = match &error {
            AccountError::WrongPassword
            | AccountError::WrongCode
            | AccountError::WrongFactor
            | AccountError::FactorMissing => StatusCode::FORBIDDEN,
            // L'interface montre alors le champ du code.
            AccountError::FactorNeeded => StatusCode::PRECONDITION_REQUIRED,
            AccountError::PairingGone => StatusCode::NOT_FOUND,
            AccountError::TooManyAttempts | AccountError::TooManyFactors => StatusCode::TOO_MANY_REQUESTS,
            AccountError::AlreadySetUp | AccountError::NameTaken | AccountError::OwnAccount => StatusCode::CONFLICT,
            AccountError::InvalidName | AccountError::InvalidPassword => StatusCode::UNPROCESSABLE_ENTITY,
            AccountError::Store(_) | AccountError::Crypto => {
                tracing::error!(?error, "demande échouée");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<StoreError> for Refused {
    fn from(error: StoreError) -> Self {
        AccountError::from(error).into()
    }
}

impl From<PlanRefused> for Refused {
    fn from(error: PlanRefused) -> Self {
        let status = match &error {
            PlanRefused::Outdated => StatusCode::CONFLICT,
            PlanRefused::Store(_) => {
                tracing::error!(?error, "plan non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<HideRefused> for Refused {
    fn from(error: HideRefused) -> Self {
        let status = match &error {
            HideRefused::Unknown(_) => StatusCode::NOT_FOUND,
            HideRefused::Store(_) => {
                tracing::error!(?error, "appareils masqués non enregistrés");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<ChangeRefused> for Refused {
    fn from(error: ChangeRefused) -> Self {
        let status = match &error {
            ChangeRefused::Unknown => StatusCode::NOT_FOUND,
            ChangeRefused::UnknownScene | ChangeRefused::Unplayable(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ChangeRefused::Stopped => StatusCode::CONFLICT,
            ChangeRefused::Silent => StatusCode::BAD_GATEWAY,
            ChangeRefused::SceneUsed(_) => StatusCode::CONFLICT,
            ChangeRefused::Store(_) => {
                tracing::error!(?error, "changement non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<BoardRefused> for Refused {
    fn from(error: BoardRefused) -> Self {
        let status = match &error {
            BoardRefused::Unknown => StatusCode::NOT_FOUND,
            BoardRefused::Reserved => StatusCode::FORBIDDEN,
            BoardRefused::TooMany => StatusCode::CONFLICT,
            BoardRefused::Store(_) => {
                tracing::error!(?error, "tableau non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<ExtensionRefused> for Refused {
    fn from(error: ExtensionRefused) -> Self {
        let status = match &error {
            ExtensionRefused::Unknown | ExtensionRefused::CardGone | ExtensionRefused::NotOffered => {
                StatusCode::NOT_FOUND
            }
            ExtensionRefused::Busy => StatusCode::SERVICE_UNAVAILABLE,
            ExtensionRefused::Outdated
            | ExtensionRefused::OtherAuthor
            | ExtensionRefused::TooMany
            | ExtensionRefused::Reserved
            | ExtensionRefused::Shipped
            | ExtensionRefused::Unused
            | ExtensionRefused::Withdrawn
            | ExtensionRefused::UpToDate
            | ExtensionRefused::Automated(_) => StatusCode::CONFLICT,
            ExtensionRefused::NoStore | ExtensionRefused::NotAsOffered => StatusCode::BAD_GATEWAY,
            ExtensionRefused::Missing => StatusCode::INTERNAL_SERVER_ERROR,
            ExtensionRefused::Load(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ExtensionRefused::Store(_) => {
                tracing::error!(?error, "extension non enregistrée");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<EsphomeRefused> for Refused {
    fn from(error: EsphomeRefused) -> Self {
        let status = match error {
            EsphomeRefused::Extension(error) => return error.into(),
            EsphomeRefused::Simulated | EsphomeRefused::Unknown => StatusCode::NOT_FOUND,
            EsphomeRefused::InvalidHost | EsphomeRefused::InvalidKey => StatusCode::UNPROCESSABLE_ENTITY,
            EsphomeRefused::TooMany => StatusCode::CONFLICT,
            EsphomeRefused::Unlinked(_) => StatusCode::BAD_GATEWAY,
            EsphomeRefused::Store(_) => {
                tracing::error!(?error, "appareil ESPHome non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<AccountRefused> for Refused {
    fn from(error: AccountRefused) -> Self {
        let status = match error {
            AccountRefused::Extension(error) => return error.into(),
            AccountRefused::Simulated
            | AccountRefused::Stopped
            | AccountRefused::Forgotten
            | AccountRefused::NoPage => StatusCode::NOT_FOUND,
            AccountRefused::Link(LinkError::Unreachable | LinkError::Refused) => StatusCode::BAD_GATEWAY,
            AccountRefused::Link(
                LinkError::Unreadable | LinkError::Stale | LinkError::Denied | LinkError::CodeNeeded,
            ) => StatusCode::UNPROCESSABLE_ENTITY,
            AccountRefused::Link(LinkError::TooMany) => StatusCode::TOO_MANY_REQUESTS,
            AccountRefused::Incomplete | AccountRefused::Service(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AccountRefused::NoRandom => StatusCode::INTERNAL_SERVER_ERROR,
            AccountRefused::Store(_) => {
                tracing::error!(?error, "compte en ligne non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<PeerRefused> for Refused {
    fn from(error: PeerRefused) -> Self {
        let status = match &error {
            PeerRefused::Simulated
            | PeerRefused::Stopped
            | PeerRefused::Unknown
            | PeerRefused::Unpaired(RequestError::UnknownNode) => StatusCode::NOT_FOUND,
            PeerRefused::InvalidHost
            | PeerRefused::InvalidAddress
            | PeerRefused::InvalidName
            | PeerRefused::Unpaired(RequestError::InvalidCode) => StatusCode::UNPROCESSABLE_ENTITY,
            PeerRefused::TooMany | PeerRefused::NoRelay => StatusCode::CONFLICT,
            PeerRefused::Unreachable | PeerRefused::Unheard | PeerRefused::Unpaired(_) => StatusCode::BAD_GATEWAY,
            PeerRefused::Store(_) => {
                tracing::error!(?error, "appareil non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<BackupError> for Refused {
    fn from(error: BackupError) -> Self {
        let status = match &error {
            BackupError::Unknown => StatusCode::NOT_FOUND,
            BackupError::Invalid | BackupError::Newer => StatusCode::UNPROCESSABLE_ENTITY,
            BackupError::TooBig => StatusCode::PAYLOAD_TOO_LARGE,
            BackupError::Incomplete => StatusCode::BAD_REQUEST,
            BackupError::File(_) | BackupError::Store(_) | BackupError::Interrupted => {
                tracing::error!(?error, "copie impossible");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<RemoteRefused> for Refused {
    fn from(error: RemoteRefused) -> Self {
        let status = match &error {
            RemoteRefused::Hostname(_) => StatusCode::UNPROCESSABLE_ENTITY,
            RemoteRefused::Exposure(error) => match error {
                ExposureError::Denied | ExposureError::UnknownDomain | ExposureError::TooDeep => {
                    StatusCode::UNPROCESSABLE_ENTITY
                }
                ExposureError::NameTaken | ExposureError::Stopped => StatusCode::CONFLICT,
                ExposureError::Unreachable | ExposureError::Refused => StatusCode::BAD_GATEWAY,
            },
            RemoteRefused::Extension(_) => StatusCode::INTERNAL_SERVER_ERROR,
            RemoteRefused::Store(_) => {
                tracing::error!(?error, "domaine non enregistré");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

impl From<UpdateError> for Refused {
    fn from(error: UpdateError) -> Self {
        let status = match &error {
            UpdateError::Unreachable | UpdateError::Unreadable => StatusCode::BAD_GATEWAY,
            UpdateError::Manual | UpdateError::Running | UpdateError::NoPrevious => StatusCode::CONFLICT,
            UpdateError::File(_) => {
                tracing::error!(%error, "demande de mise à jour impossible");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self(status, error.to_string())
    }
}

/// Explique pourquoi une demande sur le réseau Zigbee n'a pas abouti.
fn zigbee_refusal(error: RequestError) -> Refused {
    let (status, reason) = match error {
        RequestError::Offline => (StatusCode::SERVICE_UNAVAILABLE, "Zigbee2MQTT ne répond pas."),
        RequestError::InvalidName => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choisis un nom de 1 à 100 caractères, sans + ni #, qui ne finit pas par une barre et un nombre.",
        ),
        RequestError::Refused => (StatusCode::BAD_GATEWAY, "Zigbee2MQTT n'a pas pu le faire."),
        error => return refusal(error),
    };
    Refused(status, reason.into())
}

/// Explique pourquoi une demande sur le réseau Matter n'a pas abouti.
fn matter_refusal(adding: bool, error: RequestError) -> Refused {
    let (status, reason) = match error {
        RequestError::Offline => (StatusCode::SERVICE_UNAVAILABLE, "Le serveur Matter ne répond pas."),
        RequestError::InvalidName => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choisis un nom plus court : un appareil Matter en garde 32 lettres au plus, moins avec des accents.",
        ),
        RequestError::Refused if adding => (
            StatusCode::BAD_GATEWAY,
            "Appareil introuvable ou ajout refusé. Vérifie qu'il est allumé, en mode d'association, et que le code est le sien.",
        ),
        RequestError::Refused => (StatusCode::BAD_GATEWAY, "Le serveur Matter n'a pas pu le faire."),
        error => return refusal(error),
    };
    Refused(status, reason.into())
}

/// Explique pourquoi un nom d'écran n'a pas été relié.
fn esphome_refusal(error: RequestError) -> Refused {
    let (status, reason) = match error {
        RequestError::Offline => (StatusCode::SERVICE_UNAVAILABLE, "L'extension ESPHome est arrêtée."),
        RequestError::InvalidName => (StatusCode::NOT_FOUND, "L'appareil n'a jamais demandé ce nom."),
        error => return refusal(error),
    };
    Refused(status, reason.into())
}

fn refusal(error: RequestError) -> Refused {
    let (status, reason) = match error {
        RequestError::Offline => (StatusCode::SERVICE_UNAVAILABLE, "Le réseau ne répond pas."),
        RequestError::UnknownNode => (StatusCode::NOT_FOUND, "Cet appareil n'est plus dans le réseau."),
        RequestError::InvalidName => (StatusCode::UNPROCESSABLE_ENTITY, "Choisis un autre nom."),
        RequestError::NameTaken => (StatusCode::CONFLICT, "Un autre appareil porte déjà ce nom."),
        RequestError::InvalidCode => {
            (StatusCode::UNPROCESSABLE_ENTITY, "Ce code n'est pas valide. Vérifie chaque caractère.")
        }
        RequestError::UnknownDevice => (StatusCode::UNPROCESSABLE_ENTITY, "Cet appareil n'existe plus dans la maison."),
        RequestError::Refused => (StatusCode::BAD_GATEWAY, "La demande a été refusée."),
        RequestError::NoAnswer => (StatusCode::GATEWAY_TIMEOUT, "Aucune réponse n'est arrivée à temps."),
    };
    Refused(status, reason.into())
}

/// Qui fait la demande.
pub(crate) enum Visitor {
    /// La maison simulée n'a pas de compte.
    Anyone,
    Known(Arc<Accounts>, Token, Account),
}

impl Visitor {
    /// Annonce que des sessions ont pu se fermer.
    pub(crate) fn revocations(&self) -> Option<watch::Receiver<()>> {
        match self {
            Self::Anyone => None,
            Self::Known(accounts, ..) => Some(accounts.revocations()),
        }
    }

    fn admin(self) -> Result<Self, Refused> {
        match self {
            Self::Known(.., Account { role: Role::Member, .. }) => {
                Err(Refused(StatusCode::FORBIDDEN, "Seul un administrateur peut faire cela.".into()))
            }
            visitor => Ok(visitor),
        }
    }

    fn asker(&self) -> Asker {
        match self {
            Self::Anyone => Asker { account: None, admin: true },
            Self::Known(.., account) => Asker { account: Some(account.id), admin: account.role == Role::Admin },
        }
    }
}

impl Api {
    async fn visitor(&self, headers: &HeaderMap) -> Result<Visitor, Refused> {
        let Some(accounts) = &self.accounts else { return Ok(Visitor::Anyone) };
        if let Some(token) = token(headers)
            && let Some(account) = accounts.session(&token).await?
        {
            return Ok(Visitor::Known(Arc::clone(accounts), token, account));
        }
        Err(Refused(StatusCode::UNAUTHORIZED, "Connecte-toi pour continuer.".into()))
    }

    fn accounts(&self) -> Result<&Arc<Accounts>, Refused> {
        self.accounts.as_ref().ok_or_else(no_accounts)
    }

    /// Les copies, pour un administrateur seulement : elles contiennent les comptes.
    async fn backups(&self, headers: &HeaderMap) -> Result<&Arc<Backups>, Refused> {
        self.visitor(headers).await?.admin()?;
        let simulated = || Refused(StatusCode::NOT_FOUND, "La maison simulée n'a pas de sauvegarde.".into());
        self.backups.as_ref().ok_or_else(simulated)
    }

    /// La sauvegarde des tableaux : celle des comptes, qui en sont propriétaires.
    fn boards(&self) -> &Arc<Store> {
        self.accounts.as_ref().map_or_else(|| self.hub.store(), |accounts| accounts.store())
    }

    /// Le cookie de session, invisible pour les scripts et les autres sites.
    fn cookie(&self, value: &str, max_age: u32) -> Response {
        let secure = if self.encrypted { "; Secure" } else { "" };
        let cookie = format!("{COOKIE}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Strict{secure}");
        (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
    }
}

fn no_accounts() -> Refused {
    Refused(StatusCode::NOT_FOUND, "La maison simulée n'a pas de compte.".into())
}

fn token(headers: &HeaderMap) -> Option<Token> {
    let value = |wanted: &str| {
        let cookies = headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok());
        let mut pairs = cookies.flat_map(|value| value.split(';')).filter_map(|pair| pair.trim().split_once('='));
        pairs.find(|(name, _)| *name == wanted).map(|(_, value)| Token::received(value))
    };
    value(COOKIE).or_else(|| value(OLD_COOKIE))
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, Refused> {
    serde_json::from_slice(body)
        .map_err(|error| Refused(StatusCode::UNPROCESSABLE_ENTITY, format!("Demande refusée : {error}.")))
}

async fn live(State(api): State<Api>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Result<Response, Refused> {
    let visitor = api.visitor(&headers).await?;
    Ok(upgrade.max_message_size(MAX_REQUEST).on_upgrade(move |socket| serve(api.hub, visitor, socket)))
}

async fn watch_camera(
    State(api): State<Api>,
    UrlPath(device): UrlPath<DeviceId>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Refused> {
    let visitor = api.visitor(&headers).await?;
    if !api.hub.world().is_camera(&device) {
        return Err(Refused(StatusCode::NOT_FOUND, "Cet appareil n'est pas une caméra.".into()));
    }
    let upgrade = upgrade.max_message_size(cameras::MAX_SIGNAL);
    Ok(upgrade.on_upgrade(move |socket| cameras::show(api.hub, visitor, device, socket)))
}

async fn save_plan(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let NewPlan { revision, plan } = read(&body)?;
    api.hub.set_plan(revision, plan).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Api {
    /// Change le réseau Zigbee au nom d'un administrateur.
    async fn request(&self, headers: &HeaderMap, request: Request) -> Result<StatusCode, Refused> {
        self.visitor(headers).await?.admin()?;
        let no_network = || Refused(StatusCode::NOT_FOUND, "Cette maison n'a pas de réseau Zigbee.".into());
        let zigbee = self.hub.extensions.courier(&Source::Zigbee).ok_or_else(no_network)?;
        zigbee.request(request).await.map_err(zigbee_refusal)?;
        Ok(StatusCode::NO_CONTENT)
    }

    /// Change le réseau Matter au nom d'un administrateur.
    async fn request_matter(&self, headers: &HeaderMap, request: Request) -> Result<StatusCode, Refused> {
        self.visitor(headers).await?.admin()?;
        let no_network = || Refused(StatusCode::NOT_FOUND, "Cette maison n'a pas de réseau Matter.".into());
        let matter = self.hub.extensions.courier(&Source::Matter).ok_or_else(no_network)?;
        let adding = matches!(request, Request::Add(_));
        matter.request(request).await.map_err(|error| matter_refusal(adding, error))?;
        Ok(StatusCode::NO_CONTENT)
    }
}

#[derive(Deserialize)]
struct Opening {
    open: bool,
}

async fn open_network(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    let Opening { open } = read(&body)?;
    api.request(&headers, Request::Open(open)).await
}

#[derive(Deserialize)]
struct NewName {
    name: String,
}

async fn rename_node(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let NewName { name } = read(&body)?;
    api.request(&headers, Request::Rename { address, name }).await
}

#[derive(Deserialize)]
struct Removal {
    #[serde(default)]
    force: bool,
}

async fn remove_node(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    Query(Removal { force }): Query<Removal>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.request(&headers, Request::Remove { address, force }).await
}

#[derive(Deserialize)]
struct Pairing {
    code: String,
}

async fn add_matter(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let Pairing { code } = read(&body)?;
    let code = Code::new(&code).map_err(|error| matter_refusal(true, error))?;
    api.request_matter(&headers, Request::Add(code)).await
}

async fn rename_matter(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let NewName { name } = read(&body)?;
    api.request_matter(&headers, Request::Rename { address, name }).await
}

async fn remove_matter(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.request_matter(&headers, Request::Remove { address, force: false }).await
}

/// La clé ne quitte jamais le serveur : la réponse ne donne que le nom.
async fn add_esphome(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    // Le détail d'une erreur de lecture pourrait reprendre un bout de la clé.
    let board = serde_json::from_slice(&body)
        .map_err(|_| Refused(StatusCode::UNPROCESSABLE_ENTITY, "Demande illisible.".into()))?;
    Ok((StatusCode::CREATED, json(&api.hub.add_esphome(board).await?)).into_response())
}

async fn find_esphome(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.find_esphome().await?))
}

async fn remove_esphome(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.remove_esphome(&address).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// L'appareil de la maison qu'un écran commande sous ce nom.
#[derive(Deserialize)]
struct ScreenLink {
    name: String,
    device: Option<DeviceId>,
}

async fn link_esphome(
    State(api): State<Api>,
    UrlPath(address): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let ScreenLink { name, device } = read(&body)?;
    let courier = api.hub.extensions.courier(&Source::Esphome);
    let courier = courier.ok_or_else(|| esphome_refusal(RequestError::Offline))?;
    courier.request(Request::Link { address, name, device }).await.map_err(esphome_refusal)?;
    api.hub.keep_memory(&Source::Esphome).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Un élément enregistré et son numéro.
#[derive(Serialize)]
struct Numbered<T> {
    id: i64,
    #[serde(flatten)]
    item: T,
}

/// Écrit un élément tant que la maison le prête.
fn numbered(id: i64, item: &impl Serialize) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::to_value(Numbered { id, item })
}

fn list(items: Vec<Result<serde_json::Value, serde_json::Error>>) -> Result<Response, Refused> {
    Ok(json(&items.into_iter().collect::<Result<Vec<_>, _>>().map_err(StoreError::from)?))
}

fn created(id: i64) -> Response {
    (StatusCode::CREATED, json(&serde_json::json!({"id": id}))).into_response()
}

async fn list_automations(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    list(api.hub.automations(numbered))
}

async fn add_automation(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(created(api.hub.save_automation(None, read(&body)?).await?))
}

async fn change_automation(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.save_automation(Some(id), read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_automation(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.remove_automation(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_traces(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    Ok(json(&api.hub.traces(id).await?))
}

/// Réservé à qui peut enregistrer l'automatisation ensuite.
async fn play_automation(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.play(read(&body)?).await?))
}

async fn list_scenes(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    list(api.hub.scenes(numbered))
}

async fn add_scene(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(created(api.hub.save_scene(None, read(&body)?).await?))
}

async fn change_scene(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.save_scene(Some(id), read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_scene(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.remove_scene(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Un membre peut lancer une scène : il peut déjà commander chaque appareil.
async fn run_scene(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?;
    match api.hub.run_scene(id).await? {
        0 => Ok(StatusCode::NO_CONTENT),
        refused => Err(Refused(StatusCode::CONFLICT, format!("Réglages impossibles dans cette scène : {refused}."))),
    }
}

async fn list_boards(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    let asker = api.visitor(&headers).await?.asker();
    let boards = api.boards().boards(asker).await?;
    Ok(json(&boards.into_iter().map(|(id, item)| Numbered { id, item }).collect::<Vec<_>>()))
}

async fn add_board(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<Response, Refused> {
    let asker = api.visitor(&headers).await?.asker();
    Ok(created(api.boards().add_board(asker, read(&body)?).await?))
}

async fn change_board(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let asker = api.visitor(&headers).await?.asker();
    api.boards().change_board(asker, id, read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_board(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    let asker = api.visitor(&headers).await?.asker();
    api.boards().remove_board(asker, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ce que disent les extensions, dans cette langue. Un membre voit aussi leurs appareils.
async fn extension_phrases(
    State(api): State<Api>,
    UrlPath(language): UrlPath<String>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    let translations = api.hub.translations();
    Ok(json(&translations.phrases(&language).unwrap_or(&Phrases::new())))
}

async fn list_extensions(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.extensions.list()))
}

/// Le programme n'est lu qu'après la vérification du compte : il peut être gros.
async fn install_extension(State(api): State<Api>, headers: HeaderMap, body: Body) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    let too_big = |_| Refused(StatusCode::PAYLOAD_TOO_LARGE, "Ce fichier est trop gros pour une extension.".into());
    let program = to_bytes(body, MAX_PROGRAM).await.map_err(too_big)?;
    Ok((StatusCode::CREATED, json(&api.hub.install(program.into()).await?)).into_response())
}

fn extension(id: String) -> Result<ExtensionId, Refused> {
    ExtensionId::try_from(id).map_err(|_| ExtensionRefused::Unknown.into())
}

async fn choose_extension(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.choose(&extension(id)?, read(&body)?).await?))
}

async fn remove_extension(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.uninstall(&extension(id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_account(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    #[derive(Deserialize)]
    struct Written {
        fields: BTreeMap<String, String>,
    }
    api.visitor(&headers).await?.admin()?;
    // Une page de connexion n'a rien à savoir d'avance : la demande est vide, ou `null`.
    let written = if body.is_empty() { None } else { secret::<Option<Written>>(&body)? };
    let fields = written.map(|written| written.fields).unwrap_or_default();
    Ok(match api.hub.begin_account(&extension(id)?, fields).await? {
        Begun::Page(url) => json(&LinkNext::Page { url }),
        Begun::Scan(text) => json(&LinkNext::Scan(Squares::of(&text)?)),
        Begun::Linked => StatusCode::NO_CONTENT.into_response(),
    })
}

/// Ce que la personne doit faire ensuite pour relier un compte.
#[derive(Serialize)]
#[serde(tag = "way", rename_all = "snake_case")]
enum LinkNext {
    /// Se connecter sur cette page.
    Page { url: String },
    /// Balayer ce code QR avec l'application du service.
    Scan(Squares),
}

/// Lit une demande qui porte un secret : le détail d'une erreur pourrait en reprendre un
/// bout.
fn secret<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Refused> {
    serde_json::from_slice(body).map_err(|_| Refused(StatusCode::UNPROCESSABLE_ENTITY, "Demande illisible.".into()))
}

async fn cancel_account(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.cancel_account(&extension(id)?);
    Ok(StatusCode::NO_CONTENT)
}

async fn finish_account(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let linked = api.hub.finish_account(&extension(id)?, secret::<Finished>(&body)?).await?;
    // La personne n'a pas encore fini dans l'application du service.
    Ok(if linked { StatusCode::NO_CONTENT } else { StatusCode::ACCEPTED })
}

async fn unlink_account(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.unlink_account(&extension(id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_peer(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok((StatusCode::CREATED, json(&api.hub.add_peer(&extension(id)?, read(&body)?).await?)).into_response())
}

async fn find_peers(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.find_peers(&extension(id)?).await?))
}

async fn remove_peer(
    State(api): State<Api>,
    UrlPath((id, peer)): UrlPath<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.remove_peer(&extension(id)?, &peer).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Le code qu'un appareil affiche, ou rien pour qu'il en affiche un nouveau.
#[derive(Deserialize)]
struct ShownOnScreen {
    code: Option<String>,
}

async fn pair_peer(
    State(api): State<Api>,
    UrlPath((id, peer)): UrlPath<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    // Le détail d'une erreur de lecture pourrait reprendre un bout du code.
    let ShownOnScreen { code } = serde_json::from_slice(&body)
        .map_err(|_| Refused(StatusCode::UNPROCESSABLE_ENTITY, "Demande illisible.".into()))?;
    api.hub.pair_peer(&extension(id)?, peer, code).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn known_offers(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.hub.offered()))
}

async fn published_offers(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.look_in_store().await?;
    Ok(json(&api.hub.offered()))
}

/// L'extension vient toujours du magasin : la demande ne donne que son nom.
async fn install_offer(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok((StatusCode::CREATED, json(&api.hub.install_offer(&extension(id)?).await?)).into_response())
}

/// Un écran décrit par une extension. Ouvert aux membres, comme ses cartes. Le
/// fuseau horaire est dans `zone`, tout le reste règle l'écran.
async fn visit_screen(
    State(api): State<Api>,
    UrlPath((id, screen)): UrlPath<(String, String)>,
    Query(written): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    let gone = || Refused(StatusCode::NOT_FOUND, "L'extension de cet écran est arrêtée ou retirée.".into());
    let (zones, settings): (Vec<_>, Vec<_>) = written.into_iter().partition(|(name, _)| name == "zone");
    let settings = Settings::try_from(settings)
        .map_err(|_| Refused(StatusCode::UNPROCESSABLE_ENTITY, "Ce réglage est illisible.".into()))?;
    let zone = zones.into_iter().next().map(|(_, zone)| zone).filter(|zone| zone.len() <= 64).unwrap_or("UTC".into());
    let named = |id| CardId::try_from(id).map_err(|_| gone());
    let screen = named(screen)?;
    let visitor = api.hub.extensions.visitor(&extension(id)?, &screen).ok_or_else(gone)?;
    let silent = || Refused(StatusCode::BAD_GATEWAY, "L'extension n'a pas pu préparer cet écran.".into());
    Ok(json(&visitor.visit(&screen, settings, zone, now_s()).await.ok_or_else(silent)?))
}

/// Ouvert aux membres : l'extension garde les seuls droits donnés par un administrateur.
async fn tap_card(
    State(api): State<Api>,
    UrlPath((id, card, button)): UrlPath<(String, String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?;
    let named = |id| CardId::try_from(id).map_err(|_| ExtensionRefused::CardGone);
    api.hub.extensions.tap(&extension(id)?, named(card)?, named(button)?)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_place(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    Ok(json(&api.hub.place()))
}

async fn set_place(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.set_place(read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_theme(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.hub.set_theme(read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Des appareils à masquer sur tous les écrans, ou à montrer de nouveau.
#[derive(Deserialize)]
struct Hiding {
    devices: Vec<DeviceId>,
    hidden: bool,
}

async fn hide_devices(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let Hiding { devices, hidden } = read(&body)?;
    api.hub.set_hidden(devices, hidden).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Toutes les informations à masquer d'un appareil, à la place des précédentes.
#[derive(Deserialize)]
struct Concealing {
    hidden: Details,
}

async fn conceal_details(
    State(api): State<Api>,
    UrlPath(device): UrlPath<DeviceId>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    let Concealing { hidden } = read(&body)?;
    api.hub.conceal(device, hidden).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// La présence de la personne connectée.
#[derive(Deserialize)]
struct Presence {
    home: bool,
}

async fn get_presence(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    let occupied = api.hub.occupied();
    let home = match api.visitor(&headers).await? {
        Visitor::Anyone => occupied.unwrap_or(true),
        Visitor::Known(accounts, _, account) => accounts.is_home(account.id).await?,
    };
    Ok(json(&serde_json::json!({"home": home, "occupied": occupied})))
}

async fn set_presence(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    let visitor = api.visitor(&headers).await?;
    let Presence { home } = read(&body)?;
    match visitor {
        Visitor::Anyone => api.hub.set_occupied(Some(home)),
        Visitor::Known(accounts, _, account) => {
            accounts.set_home(account.id, home).await?;
            api.follow_presence().await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

impl Api {
    /// Relit qui est à la maison, après un changement des comptes.
    async fn follow_presence(&self) -> Result<(), Refused> {
        let _saving = self.hub.saving.lock().await;
        self.hub.set_occupied(self.accounts()?.occupied()?);
        Ok(())
    }
}

/// La courbe demandée.
#[derive(Deserialize)]
struct Wanted {
    device: DeviceId,
    capability: Capability,
    period: Period,
}

async fn history(
    State(api): State<Api>,
    headers: HeaderMap,
    Query(Wanted { device, capability, period }): Query<Wanted>,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?;
    let measure = recorded(capability)
        .ok_or_else(|| Refused(StatusCode::UNPROCESSABLE_ENTITY, "Cette valeur n'a pas d'historique.".into()))?;
    Ok(json(&api.hub.store().curve(device, measure, period, now_s()).await?))
}

async fn list_backups(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    Ok(json(&api.backups(&headers).await?.list().await?))
}

async fn create_backup(State(api): State<Api>, headers: HeaderMap) -> Result<StatusCode, Refused> {
    api.backups(&headers).await?.create(Kind::Manual).await?;
    Ok(StatusCode::CREATED)
}

async fn import_backup(State(api): State<Api>, headers: HeaderMap, body: Body) -> Result<StatusCode, Refused> {
    api.backups(&headers).await?.import(body).await?;
    Ok(StatusCode::CREATED)
}

fn backup(id: &str) -> Result<BackupId, Refused> {
    BackupId::read(id).ok_or_else(|| BackupError::Unknown.into())
}

async fn download_backup(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    request: HttpRequest,
) -> Result<Response, Refused> {
    let id = backup(&id);
    let path = api.backups(request.headers()).await?.file(id?)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let headers = [
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"genkano-{name}\"")),
        (header::CACHE_CONTROL, "no-store".into()),
    ];
    let file = ServeFile::new(&path).try_call(request).await.map_err(BackupError::from)?;
    Ok((headers, file.map(Body::new)).into_response())
}

async fn remove_backup(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    let backups = api.backups(&headers).await?;
    backups.delete(backup(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Le serveur redémarre juste après sa réponse.
async fn restore_backup(
    State(api): State<Api>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    let backups = api.backups(&headers).await?;
    backups.restore(backup(&id)?).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn installed_version(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.updates.installed()))
}

async fn published_version(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.updates.published().await?))
}

/// Comme [`logs`], pour un administrateur.
async fn change_log(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.updates.journal()))
}

#[derive(Deserialize)]
struct VersionChange {
    wanted: WantedVersion,
}

/// Genkano s'arrête et redémarre un peu après cette réponse.
async fn change_version(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    // Une maison simulée est ouverte à tous : personne n'y change le programme.
    if api.accounts.is_none() {
        return Err(UpdateError::Manual.into());
    }
    let VersionChange { wanted } = read(&body)?;
    api.updates.ask(wanted)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct WantedLog {
    /// Le moment du dernier message déjà reçu, pour ne pas renvoyer ceux d'avant.
    #[serde(default)]
    since: u64,
}

/// Un journal nomme les appareils, les adresses et les pannes : il est pour un
/// administrateur.
async fn logs(
    State(api): State<Api>,
    headers: HeaderMap,
    Query(WantedLog { since }): Query<WantedLog>,
) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.logs.read(since)))
}

/// Ce que l'interface doit montrer en s'ouvrant.
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Session {
    /// Aucun compte n'est nécessaire.
    Open,
    /// Le premier compte reste à créer.
    Setup,
    SignedOut,
    SignedIn {
        account: Account,
    },
}

async fn session(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    let session = match api.visitor(&headers).await {
        Ok(Visitor::Anyone) => Session::Open,
        Ok(Visitor::Known(_, _, account)) => Session::SignedIn { account },
        Err(Refused(StatusCode::UNAUTHORIZED, _)) => {
            if api.accounts()?.setup_code().await?.is_some() {
                Session::Setup
            } else {
                Session::SignedOut
            }
        }
        Err(refused) => return Err(refused),
    };
    Ok(json(&session))
}

#[derive(Deserialize)]
struct Setup {
    code: String,
    name: String,
    password: String,
}

async fn set_up(State(api): State<Api>, Known(caller): Known<Caller>, body: Bytes) -> Result<Response, Refused> {
    let Setup { code, name, password } = read(&body)?;
    let token = api.accounts()?.set_up(caller.home()?.address, &code, &name, password).await?;
    api.follow_presence().await?;
    Ok(api.cookie(token.as_str(), COOKIE_AGE))
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
    /// Demandé hors de la maison.
    #[serde(default)]
    code: Option<String>,
}

async fn log_in(
    State(api): State<Api>,
    Known(Caller { address, outside }): Known<Caller>,
    body: Bytes,
) -> Result<Response, Refused> {
    let Login { name, password, code } = read(&body)?;
    let place = if outside { Place::Outside { code: code.as_deref() } } else { Place::Home };
    let token = api.accounts()?.log_in(address, &name, password, place).await?;
    Ok(api.cookie(token.as_str(), COOKIE_AGE))
}

async fn log_out(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    if let Some(token) = token(&headers) {
        api.accounts()?.log_out(&token).await?;
    }
    Ok(api.cookie("", 0))
}

#[derive(Deserialize)]
struct NewPassword {
    current: String,
    new: String,
}

async fn change_password(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let Visitor::Known(accounts, token, account) = api.visitor(&headers).await? else { return Err(no_accounts()) };
    let NewPassword { current, new } = read(&body)?;
    accounts.change_password(caller.address, &account, &token, current, new).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_accounts(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    api.visitor(&headers).await?.admin()?;
    Ok(json(&api.accounts()?.list().await?))
}

async fn create_account(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Result<StatusCode, Refused> {
    api.visitor(&headers).await?.admin()?;
    api.accounts()?.create(read::<NewAccount>(&body)?).await?;
    api.follow_presence().await?;
    Ok(StatusCode::CREATED)
}

async fn delete_account(
    State(api): State<Api>,
    UrlPath(id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    let Visitor::Known(accounts, _, admin) = api.visitor(&headers).await?.admin()? else { return Err(no_accounts()) };
    accounts.delete(&admin, id).await?;
    api.follow_presence().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn json(value: &impl Serialize) -> Response {
    match serde_json::to_string(value) {
        Ok(json) => {
            let headers = [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")];
            (headers, json).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Un code QR : un carré de `size` cases, et le tracé SVG des noires.
#[derive(Serialize)]
struct Squares {
    size: i32,
    path: String,
}

impl Squares {
    fn of(text: &str) -> Result<Self, Refused> {
        let code = QrCode::encode_text(text, QrCodeEcc::Medium)
            .map_err(|_| Refused(StatusCode::INTERNAL_SERVER_ERROR, "Le code QR n'a pas pu être dessiné.".into()))?;
        let size = code.size();
        let squares = (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).filter(|(x, y)| code.get_module(*x, *y));
        Ok(Self { size, path: squares.map(|(x, y)| format!("M{x} {y}h1v1h-1z")).collect() })
    }
}

/// Le code QR d'un secret.
#[derive(Serialize)]
struct Drawing {
    secret: String,
    #[serde(flatten)]
    squares: Squares,
}

#[derive(Deserialize)]
struct Confirmation {
    password: String,
}

async fn begin_pairing(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    let Visitor::Known(accounts, _, account) = api.visitor(&headers).await? else { return Err(no_accounts()) };
    let Confirmation { password } = read(&body)?;
    let secret = accounts.begin_pairing(caller.home()?.address, &account, password).await?;
    let squares = Squares::of(&secret.uri(&account.name))?;
    Ok(json(&Drawing { secret: secret.text(), squares }))
}

#[derive(Deserialize)]
struct FirstCode {
    code: String,
}

async fn finish_pairing(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let Visitor::Known(accounts, token, account) = api.visitor(&headers).await? else { return Err(no_accounts()) };
    caller.home()?;
    let FirstCode { code } = read(&body)?;
    accounts.finish_pairing(&account, &token, &code).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_factor(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let Visitor::Known(accounts, token, account) = api.visitor(&headers).await? else { return Err(no_accounts()) };
    let Confirmation { password } = read(&body)?;
    accounts.remove_factor(caller.home()?.address, &account, &token, password).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Api {
    /// L'accès depuis Internet, pour un administrateur seulement.
    async fn remote(&self, headers: &HeaderMap) -> Result<&Arc<Remote>, Refused> {
        self.visitor(headers).await?.admin()?;
        let simulated = || Refused(StatusCode::NOT_FOUND, "La maison simulée n'a pas d'accès depuis Internet.".into());
        self.remote.as_ref().ok_or_else(simulated)
    }
}

async fn remote(State(api): State<Api>, headers: HeaderMap) -> Result<Response, Refused> {
    Ok(json(&api.remote(&headers).await?.shown()))
}

async fn open_remote(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    let remote = api.remote(&headers).await?;
    caller.home()?;
    remote.open(&api.hub, read::<WantedName>(&body)?).await?;
    Ok(json(&remote.shown()))
}

async fn close_remote(
    State(api): State<Api>,
    Known(caller): Known<Caller>,
    headers: HeaderMap,
) -> Result<StatusCode, Refused> {
    let remote = api.remote(&headers).await?;
    caller.home()?;
    remote.close().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Note d'où vient chaque demande. Hors de la maison, une session ouverte sans
/// second facteur ne compte pas : son cookie disparaît avant d'être lu.
async fn recognize(State((api, from)): State<(Api, Recognize)>, mut request: HttpRequest, next: Next) -> Response {
    let caller = from(&request);
    if caller.outside
        && let Some(accounts) = &api.accounts
        && let Some(token) = token(request.headers())
    {
        match accounts.verified(&token).await {
            Ok(true) => {}
            Ok(false) => drop(request.headers_mut().remove(header::COOKIE)),
            Err(error) => return Refused::from(error).into_response(),
        }
    }
    request.extensions_mut().insert(caller);
    next.run(request).await
}

/// Cloudflare accepte aussi les visites en clair : elles repartent chiffrées,
/// avant qu'un mot de passe ne circule.
async fn encrypted_only(request: HttpRequest, next: Next) -> Response {
    let headers = request.headers();
    if headers.get("x-forwarded-proto").is_some_and(|scheme| scheme == "http") {
        let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
        let place = format!("https://{host}{}", request.uri().path_and_query().map_or("/", |path| path.as_str()));
        return (StatusCode::PERMANENT_REDIRECT, [(header::LOCATION, place)]).into_response();
    }
    let mut response = next.run(request).await;
    let always = HeaderValue::from_static("max-age=31536000");
    response.headers_mut().insert(header::STRICT_TRANSPORT_SECURITY, always);
    response
}

/// Refuse les autres sites ouverts dans le même navigateur, qui peuvent joindre
/// un serveur local. Seul un navigateur envoie son origine.
async fn same_origin_only(request: HttpRequest, next: Next) -> Response {
    if same_origin(request.uri(), request.headers()) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "Cette page ne peut pas piloter la maison.").into_response()
    }
}

fn same_origin(uri: &Uri, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    // HTTP/2 place l'hôte dans l'adresse demandée, HTTP/1.1 dans un en-tête.
    let host = match uri.authority() {
        Some(authority) => Some(authority.as_str()),
        None => headers.get(header::HOST).and_then(|host| host.to_str().ok()),
    };
    let origin = origin.to_str().ok().and_then(|origin| origin.split_once("://"));
    matches!((origin, host), (Some((_, origin)), Some(host)) if origin.eq_ignore_ascii_case(host))
}

async fn serve(hub: Arc<Hub>, visitor: Visitor, mut socket: WebSocket) {
    let mut revocations = visitor.revocations();
    // La session a pu se fermer pendant l'ouverture de cette connexion.
    if !still_open(&visitor).await {
        return;
    }
    let (snapshot, mut messages) = hub.subscribe();
    if send(&mut socket, Message::Text(snapshot)).await.is_err() {
        return;
    }
    let mut ping = interval(PING);
    let mut heard = Instant::now();
    loop {
        let reply = tokio::select! {
            message = messages.recv() => match message {
                Ok(message) => Message::Text(message),
                // Trop de retard : l'état complet remplace les messages perdus.
                Err(RecvError::Lagged(_)) => {
                    let (snapshot, fresh) = hub.subscribe();
                    messages = fresh;
                    Message::Text(snapshot)
                }
                Err(RecvError::Closed) => return,
            },
            request = socket.recv() => {
                let Some(Ok(request)) = request else { return };
                heard = Instant::now();
                match request {
                    Message::Text(text) => match handle(&hub, &text).await {
                        Ok(()) => continue,
                        Err(refusal) => Message::Text(refusal),
                    },
                    Message::Close(_) => return,
                    _ => continue,
                }
            }
            () = revoked(&mut revocations) => {
                if !still_open(&visitor).await {
                    let _ = send(&mut socket, Message::Close(None)).await;
                    return;
                }
                continue;
            }
            _ = ping.tick() => {
                // La vérification prolonge aussi la session d'un écran toujours allumé.
                if heard.elapsed() > SILENCE || !still_open(&visitor).await {
                    return;
                }
                if send(&mut socket, Message::Ping(Default::default())).await.is_err() {
                    return;
                }
                // Une page web ne voit pas les pings : ce message lui montre que
                // la connexion vit encore.
                Message::Text(alive())
            }
        };
        if send(&mut socket, reply).await.is_err() {
            return;
        }
    }
}

/// Attend qu'une session ait pu se fermer.
pub(crate) async fn revoked(revocations: &mut Option<watch::Receiver<()>>) {
    if let Some(receiver) = revocations
        && receiver.changed().await.is_ok()
    {
        return;
    }
    std::future::pending().await
}

pub(crate) async fn still_open(visitor: &Visitor) -> bool {
    match visitor {
        Visitor::Anyone => true,
        Visitor::Known(accounts, token, _) => matches!(accounts.session(token).await, Ok(Some(_))),
    }
}

pub(crate) async fn send(socket: &mut WebSocket, message: Message) -> Result<(), ()> {
    match timeout(SEND, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

async fn handle(hub: &Hub, text: &str) -> Result<(), Utf8Bytes> {
    if let Ok(Adjusted { device, control, value }) = serde_json::from_str(text) {
        return hub.adjust(device, control, value).await.map_err(|reason| rejected(&reason));
    }
    let DeviceCommand { device, command } =
        serde_json::from_str(text).map_err(|error| rejected(&format!("commande illisible : {error}")))?;
    hub.command(device, command, None).await.map_err(|reason| rejected(&reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(host: &str, origin: &str) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        headers.insert(header::ORIGIN, origin.parse().unwrap());
        same_origin(&Uri::from_static("/api/v1/plan"), &headers)
    }

    #[test]
    fn only_our_own_pages_may_connect() {
        assert!(same_origin(&Uri::default(), &HeaderMap::new()));
        let mut http2 = HeaderMap::new();
        http2.insert(header::ORIGIN, "https://maison:8420".parse().unwrap());
        assert!(same_origin(&Uri::from_static("https://maison:8420/api/v1/plan"), &http2));
        assert!(!same_origin(&Uri::from_static("https://autre:8420/api/v1/plan"), &http2));
        assert!(allowed("localhost:8420", "http://localhost:8420"));
        assert!(allowed("[::1]:8420", "https://[::1]:8420"));
        assert!(!allowed("localhost:8420", "https://pirate.example"));
        assert!(!allowed("localhost:8420", "http://localhost:9000"));
        assert!(!allowed("localhost:8420", "null"));
    }

    #[tokio::test]
    async fn no_other_site_frames_a_page() {
        let response = protect(StatusCode::OK.into_response()).await;
        assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "frame-ancestors 'none'");
        assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }

    #[test]
    fn a_visitor_is_at_home_or_not() {
        let from = |peer: &str, names: &[(&'static str, &'static str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in names {
                headers.append(*name, HeaderValue::from_static(value));
            }
            Caller::direct(peer.parse().unwrap(), &headers).outside
        };
        assert!(!from("192.168.1.4", &[]));
        assert!(from("203.0.113.4", &[]));
        // Un relais de la maison annonce ses visiteurs. Seul le dernier maillon est le sien.
        assert!(!from("127.0.0.1", &[("x-forwarded-for", "203.0.113.4, 192.168.1.4")]));
        assert!(from("127.0.0.1", &[("x-forwarded-for", "192.168.1.4, 203.0.113.4")]));
        assert!(from("127.0.0.1", &[("x-forwarded-for", "192.168.1.4"), ("x-forwarded-for", "203.0.113.4")]));
        assert!(from("127.0.0.1", &[("x-forwarded-for", "unknown")]));
        assert!(from("127.0.0.1", &[("cf-connecting-ip", "192.168.1.4")]));
        assert!(from("127.0.0.1", &[("forwarded", "for=192.168.1.4")]));
    }

    #[test]
    fn the_session_is_found_among_the_cookies() {
        let mut headers = HeaderMap::new();
        assert!(token(&headers).is_none());
        headers.insert(header::COOKIE, "rusty_home_session=old; b=2".parse().unwrap());
        assert_eq!(token(&headers).unwrap().as_str(), "old");
        headers.insert(header::COOKIE, "rusty_home_session=old; genkano_session=abc; b=2".parse().unwrap());
        assert_eq!(token(&headers).unwrap().as_str(), "abc");
    }
}
