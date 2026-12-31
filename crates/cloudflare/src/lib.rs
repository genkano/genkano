//! Prépare un tunnel Cloudflare, sans réseau : chaque étape dit quoi demander,
//! et la réponse mène à la suivante.
//!
//! Le domaine est cherché dans le compte, le tunnel est créé, puis le nom y mène.
//! Un nom qui sert déjà à autre chose n'est jamais remplacé.

use std::collections::VecDeque;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Le serveur de Cloudflare.
pub const SERVER: &str = "https://api.cloudflare.com";
/// Écrit sur l'entrée DNS : elle est à Genkano, qui peut la changer.
const COMMENT: &str = "Genkano";
const TUNNELS: &str = ".cfargotunnel.com";

/// Comment demander.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Lire.
    Get,
    /// Créer.
    Post,
    /// Changer.
    Patch,
    /// Effacer.
    Delete,
}

/// Une demande à Cloudflare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Le geste.
    pub method: Method,
    /// L'adresse complète.
    pub url: String,
    /// Un texte JSON, vide pour lire.
    pub body: String,
}

/// Pourquoi le tunnel n'est pas prêt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Le jeton est faux, ou n'a pas tous les droits.
    Denied,
    /// Le domaine n'est pas dans ce compte.
    UnknownDomain,
    /// Le nom a plus d'un niveau sous le domaine.
    TooDeep,
    /// Le nom mène déjà ailleurs.
    NameTaken,
    /// Une réponse inattendue, à écrire dans le journal.
    Refused(String),
}

/// La suite du travail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Faire cette demande, puis donner sa réponse à [`Setup::answer`].
    Ask(Request),
    /// Le nom mène au tunnel.
    Done {
        /// Le compte Cloudflare.
        account: String,
        /// Le tunnel.
        tunnel: String,
    },
    /// Rien n'est ouvert.
    Failed(Failure),
}

#[derive(Debug, Clone)]
struct Zone {
    id: String,
    account: String,
}

#[derive(Debug, Clone)]
enum Stage {
    /// Cherche le domaine, du nom le plus long au plus court.
    Domain {
        left: VecDeque<String>,
        asked: String,
    },
    /// Lit ce que le nom désigne déjà.
    Name {
        zone: Zone,
    },
    Tunnel {
        zone: Zone,
        record: Option<String>,
    },
    Point {
        zone: Zone,
        tunnel: String,
    },
    /// Le nom n'a pas suivi : le tunnel inutile est effacé.
    Undo(Failure),
}

/// La préparation d'un tunnel.
pub struct Setup {
    hostname: String,
    secret: String,
    /// Distingue ce tunnel d'un plus ancien, resté dans le compte.
    mark: String,
    stage: Stage,
}

#[derive(Deserialize)]
struct FoundZone {
    id: String,
    name: String,
    account: Owner,
}

#[derive(Deserialize)]
struct Owner {
    id: String,
}

#[derive(Deserialize)]
struct Record {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    content: String,
    #[serde(default)]
    comment: Option<String>,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

fn ask(method: Method, path: &str, body: &Value) -> Step {
    let body = if body.is_null() { String::new() } else { body.to_string() };
    Step::Ask(Request { method, url: format!("{SERVER}/client/v4{path}"), body })
}

fn find(domain: &str) -> Step {
    ask(Method::Get, &format!("/zones?name={domain}"), &Value::Null)
}

/// Un identifiant de Cloudflare entre ensuite dans une adresse.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

/// Le contenu d'une réponse réussie.
fn read<T: DeserializeOwned>(status: u16, body: &[u8]) -> Result<T, Failure> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        result: Value,
        #[serde(default)]
        errors: Vec<Reason>,
    }
    #[derive(Deserialize)]
    struct Reason {
        code: i64,
        message: String,
    }
    let answer: Option<Answer> = serde_json::from_slice(body).ok();
    if matches!(status, 401 | 403) {
        return Err(Failure::Denied);
    }
    let errors = answer.iter().flat_map(|answer| &answer.errors);
    let reasons: Vec<_> = errors.map(|Reason { code, message }| format!("{message} ({code})")).collect();
    // Un jeton mal écrit donne « Invalid format for Authorization header » avec 400.
    if status == 400
        && reasons.iter().any(|reason| reason.contains("Authorization") || reason.contains("request headers"))
    {
        return Err(Failure::Denied);
    }
    let refused = || Failure::Refused(format!("réponse {status} {}", reasons.join(", ")));
    if !(200..300).contains(&status) {
        return Err(refused());
    }
    answer.and_then(|answer| serde_json::from_value(answer.result).ok()).ok_or_else(refused)
}

impl Setup {
    /// Commence avec un nom déjà vérifié et le secret du futur tunnel. `mark`
    /// distingue les tunnels successifs du même nom.
    pub fn new(hostname: String, secret: String, mark: String) -> (Self, Step) {
        let ends = hostname.char_indices().filter(|(_, c)| *c == '.').map(|(at, _)| &hostname[at + 1..]);
        let mut left: VecDeque<String> =
            [hostname.as_str()].into_iter().chain(ends).filter(|name| name.contains('.')).map(Into::into).collect();
        let asked = left.pop_front().unwrap_or_default();
        let step = find(&asked);
        (Self { hostname, secret, mark, stage: Stage::Domain { left, asked } }, step)
    }

    /// Lit la réponse à la dernière demande.
    pub fn answer(&mut self, status: u16, body: &[u8]) -> Step {
        self.next(status, body).unwrap_or_else(Step::Failed)
    }

    fn next(&mut self, status: u16, body: &[u8]) -> Result<Step, Failure> {
        let (stage, step) = match self.stage.clone() {
            Stage::Domain { mut left, asked } => {
                let zones: Vec<FoundZone> = read(status, body)?;
                match zones.into_iter().find(|zone| zone.name == asked) {
                    Some(FoundZone { id, account, .. }) if plain(&id) && plain(&account.id) => {
                        // Le certificat gratuit couvre le domaine et un seul niveau en dessous.
                        let below = self.hostname.strip_suffix(&asked).unwrap_or_default().trim_end_matches('.');
                        if below.contains('.') {
                            return Err(Failure::TooDeep);
                        }
                        let step =
                            ask(Method::Get, &format!("/zones/{id}/dns_records?name={}", self.hostname), &Value::Null);
                        (Stage::Name { zone: Zone { id, account: account.id } }, step)
                    }
                    Some(_) => return Err(Failure::Refused("identifiant inattendu".into())),
                    None => {
                        let asked = left.pop_front().ok_or(Failure::UnknownDomain)?;
                        let step = find(&asked);
                        (Stage::Domain { left, asked }, step)
                    }
                }
            }
            Stage::Name { zone } => {
                let records: Vec<Record> = read(status, body)?;
                let own = |record: &Record| {
                    record.kind == "CNAME"
                        && record.content.ends_with(TUNNELS)
                        && record.comment.as_deref() == Some(COMMENT)
                        && plain(&record.id)
                };
                // Un texte ou une règle de courrier peut partager le nom, pas une autre adresse.
                let taken = |record: &&Record| matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME" | "HTTPS" | "NS");
                let mut leading = records.iter().filter(taken);
                let record = match (leading.next(), leading.next()) {
                    (None, _) => None,
                    (Some(record), None) if own(record) => Some(record.id.clone()),
                    _ => return Err(Failure::NameTaken),
                };
                let name = format!("Genkano {} {}", self.hostname, self.mark);
                let body = json!({"name": name, "tunnel_secret": self.secret, "config_src": "local"});
                let step = ask(Method::Post, &format!("/accounts/{}/cfd_tunnel", zone.account), &body);
                (Stage::Tunnel { zone, record }, step)
            }
            Stage::Tunnel { zone, record } => {
                let Created { id: tunnel } = read(status, body)?;
                if !plain(&tunnel) {
                    return Err(Failure::Refused("identifiant inattendu".into()));
                }
                let target = json!({
                    "type": "CNAME",
                    "name": self.hostname,
                    "content": format!("{tunnel}{TUNNELS}"),
                    "proxied": true,
                    "ttl": 1,
                    "comment": COMMENT,
                });
                let records = format!("/zones/{}/dns_records", zone.id);
                let step = match record {
                    Some(record) => ask(Method::Patch, &format!("{records}/{record}"), &target),
                    None => ask(Method::Post, &records, &target),
                };
                (Stage::Point { zone, tunnel }, step)
            }
            Stage::Point { zone, tunnel } => match read::<Created>(status, body) {
                Ok(_) => return Ok(Step::Done { account: zone.account, tunnel }),
                Err(failure) => {
                    let path = format!("/accounts/{}/cfd_tunnel/{tunnel}", zone.account);
                    (Stage::Undo(failure), ask(Method::Delete, &path, &Value::Null))
                }
            },
            Stage::Undo(failure) => return Err(failure),
        };
        self.stage = stage;
        Ok(step)
    }

    /// Une demande est restée sans réponse. Rend ce qui avait déjà échoué avant,
    /// ou `None` si Cloudflare est simplement muet.
    pub fn earlier(&self) -> Option<Failure> {
        match &self.stage {
            Stage::Undo(failure) => Some(failure.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZONE: &str = r#"{"success":true,"errors":[],"messages":[],"result":[{"id":"023e105f4ecef8ad9ca31a8372d0c353","name":"example.com","status":"active","account":{"id":"0123456789abcdef0123456789abcdef","name":"Vous"}}]}"#;
    const NOTHING: &str = r#"{"success":true,"errors":[],"messages":[],"result":[]}"#;
    const TUNNEL: &str =
        r#"{"success":true,"errors":[],"result":{"id":"6ff42ae2-765d-4adf-8112-31c55c1551ef","name":"a"}}"#;
    const RECORD: &str = r#"{"success":true,"errors":[],"result":{"id":"372e67954025e0ba6aaa6d586b9e0b59"}}"#;

    fn setup(hostname: &str) -> (Setup, Step) {
        Setup::new(hostname.into(), "c2VjcmV0".into(), "7".into())
    }

    fn asked(step: Step) -> (Method, String, Value) {
        let Step::Ask(Request { method, url, body }) = step else { panic!("{step:?}") };
        let path = url.strip_prefix("https://api.cloudflare.com/client/v4").unwrap().to_owned();
        (method, path, if body.is_empty() { Value::Null } else { serde_json::from_str(&body).unwrap() })
    }

    /// Avance jusqu'à la lecture des entrées du nom.
    fn named() -> Setup {
        let (mut setup, first) = setup("maison.example.com");
        assert_eq!(asked(first).1, "/zones?name=maison.example.com");
        assert_eq!(asked(setup.answer(200, NOTHING.as_bytes())).1, "/zones?name=example.com");
        let (method, path, _) = asked(setup.answer(200, ZONE.as_bytes()));
        assert_eq!(method, Method::Get);
        assert_eq!(path, "/zones/023e105f4ecef8ad9ca31a8372d0c353/dns_records?name=maison.example.com");
        setup
    }

    #[test]
    fn a_new_name_leads_to_a_new_tunnel() {
        let mut setup = named();
        let (method, path, body) = asked(setup.answer(200, NOTHING.as_bytes()));
        assert_eq!((method, path.as_str()), (Method::Post, "/accounts/0123456789abcdef0123456789abcdef/cfd_tunnel"));
        assert_eq!(
            body,
            json!({"name": "Genkano maison.example.com 7", "tunnel_secret": "c2VjcmV0", "config_src": "local"})
        );
        let (method, _, body) = asked(setup.answer(200, TUNNEL.as_bytes()));
        assert_eq!(method, Method::Post);
        assert_eq!(body["content"], "6ff42ae2-765d-4adf-8112-31c55c1551ef.cfargotunnel.com");
        assert_eq!(body["proxied"], true);
        let done = Step::Done {
            account: "0123456789abcdef0123456789abcdef".into(),
            tunnel: "6ff42ae2-765d-4adf-8112-31c55c1551ef".into(),
        };
        assert_eq!(setup.answer(200, RECORD.as_bytes()), done);
    }

    #[test]
    fn only_our_own_entry_is_replaced() {
        let records = |kind: &str, content: &str, comment: &str| {
            json!({"result": [{"id": "372e6795", "type": kind, "content": content, "comment": comment}]}).to_string()
        };
        let ours = records("CNAME", "ancien.cfargotunnel.com", "Genkano");
        let mut setup = named();
        asked(setup.answer(200, ours.as_bytes()));
        let (method, path, _) = asked(setup.answer(200, TUNNEL.as_bytes()));
        assert_eq!(method, Method::Patch);
        assert!(path.ends_with("/dns_records/372e6795"));
        for other in [
            records("A", "192.0.2.1", ""),
            records("CNAME", "autre.cfargotunnel.com", ""),
            records("CNAME", "blog.example.net", "Genkano"),
        ] {
            assert_eq!(named().answer(200, other.as_bytes()), Step::Failed(Failure::NameTaken));
        }
        // Une vérification écrite dans un texte ne gêne personne.
        let text = records("TXT", "verification", "");
        assert_eq!(asked(named().answer(200, text.as_bytes())).0, Method::Post);
    }

    #[test]
    fn a_failure_leaves_no_tunnel_behind() {
        let mut setup = named();
        setup.answer(200, NOTHING.as_bytes());
        setup.answer(200, TUNNEL.as_bytes());
        let (method, path, _) = asked(setup.answer(403, b"{}"));
        assert_eq!(method, Method::Delete);
        assert!(path.ends_with("/cfd_tunnel/6ff42ae2-765d-4adf-8112-31c55c1551ef"));
        assert_eq!(setup.earlier(), Some(Failure::Denied));
        assert_eq!(setup.answer(200, b"{}"), Step::Failed(Failure::Denied));
    }

    #[test]
    fn the_reason_of_a_refusal_is_understood() {
        let malformed =
            br#"{"success":false,"errors":[{"code":6003,"message":"Invalid request headers"}],"result":null}"#;
        assert_eq!(setup("a.example.com").0.answer(400, malformed), Step::Failed(Failure::Denied));
        assert_eq!(setup("a.example.com").0.answer(403, b"<html>"), Step::Failed(Failure::Denied));
        let broken = br#"{"success":false,"errors":[{"code":10000,"message":"Oups"}],"result":null}"#;
        let step = setup("a.example.com").0.answer(500, broken);
        assert_eq!(step, Step::Failed(Failure::Refused("réponse 500 Oups (10000)".into())));

        let (mut lost, _) = setup("a.example.com");
        lost.answer(200, NOTHING.as_bytes());
        assert_eq!(lost.answer(200, NOTHING.as_bytes()), Step::Failed(Failure::UnknownDomain));

        let (mut deep, _) = setup("a.b.example.com");
        deep.answer(200, NOTHING.as_bytes());
        deep.answer(200, NOTHING.as_bytes());
        assert_eq!(deep.answer(200, ZONE.as_bytes()), Step::Failed(Failure::TooDeep));
    }
}
