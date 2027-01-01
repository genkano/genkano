//! Les caméras montrées en direct.
//!
//! L'hôte porte les messages qui mettent le navigateur d'une personne et une caméra en
//! relation, et l'extension les traduit pour son service. L'image va ensuite de l'une à
//! l'autre (WebRTC), sans passer par ici.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::runtime::bindings::genkano::extension::{live, types};
use crate::supervisor::Incoming;

/// Quelques demandes au service, de dix secondes au plus chacune.
const VIEW_TIME: Duration = Duration::from_secs(25);
/// Messages en attente pour une personne. Une caméra propose une dizaine de chemins.
const WAITING: usize = 64;
const MAX_SERVERS: usize = 10;
const MAX_TEXT: usize = 2_000;
/// Une description WebRTC fait quelques kilo-octets.
const MAX_SDP: usize = 48 * 1024;

/// Pourquoi une caméra ne se montre pas.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WatchError {
    /// Elle n'est plus reliée, ou l'extension est arrêtée.
    #[error("l'extension qui relie cette caméra est arrêtée")]
    Stopped,
    /// Le service n'a pas répondu.
    #[error("le service de la caméra ne répond pas")]
    Unreachable,
    /// L'extension donne cette raison.
    #[error("{0}")]
    Refused(String),
}

/// Un serveur STUN ou TURN, comme l'attend un navigateur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IceServer {
    urls: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    username: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    credential: String,
}

impl IceServer {
    fn new(live::IceServer { url, username, credential }: live::IceServer) -> Option<Self> {
        let known = ["stun:", "stuns:", "turn:", "turns:"].iter().any(|scheme| url.starts_with(scheme));
        // Un navigateur refuse toute la liste si un seul relais est incomplet.
        let complete = !url.starts_with("turn") || (!username.is_empty() && !credential.is_empty());
        let short = [&url, &username, &credential].iter().all(|text| text.len() <= MAX_TEXT);
        (known && complete && short).then_some(Self { urls: url, username, credential })
    }
}

/// Un chemin possible entre le navigateur et la caméra.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    candidate: String,
    #[serde(default)]
    sdp_mid: Option<String>,
    #[serde(default, rename = "sdpMLineIndex")]
    sdp_m_line_index: Option<u16>,
}

/// Ce que la caméra et le navigateur se disent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Signal {
    /// Le navigateur dit ce qu'il sait recevoir.
    Offer {
        /// Sa description, au format SDP.
        sdp: String,
    },
    /// La caméra accepte.
    Answer {
        /// Sa description, au format SDP.
        sdp: String,
    },
    /// Un chemin à essayer.
    Candidate {
        /// Ce chemin.
        candidate: Candidate,
    },
}

impl Signal {
    /// Un texte trop long ne sert à personne.
    fn is_short(&self) -> bool {
        match self {
            Self::Offer { sdp } | Self::Answer { sdp } => sdp.len() <= MAX_SDP,
            Self::Candidate { candidate: Candidate { candidate, sdp_mid, .. } } => {
                candidate.len() <= MAX_TEXT && sdp_mid.as_ref().is_none_or(|mid| mid.len() <= MAX_TEXT)
            }
        }
    }
}

impl From<Signal> for types::Signal {
    fn from(signal: Signal) -> Self {
        match signal {
            Signal::Offer { sdp } => Self::Offer(sdp),
            Signal::Answer { sdp } => Self::Answer(sdp),
            Signal::Candidate { candidate: Candidate { candidate, sdp_mid, sdp_m_line_index } } => {
                Self::Candidate(types::Candidate { candidate, sdp_mid, sdp_line: sdp_m_line_index })
            }
        }
    }
}

impl From<types::Signal> for Signal {
    fn from(signal: types::Signal) -> Self {
        match signal {
            types::Signal::Offer(sdp) => Self::Offer { sdp },
            types::Signal::Answer(sdp) => Self::Answer { sdp },
            types::Signal::Candidate(types::Candidate { candidate, sdp_mid, sdp_line }) => {
                Self::Candidate { candidate: Candidate { candidate, sdp_mid, sdp_m_line_index: sdp_line } }
            }
        }
    }
}

/// Ce que l'extension dit d'une caméra regardée.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    Ready(Vec<IceServer>),
    Signal(Signal),
    Failed(String),
}

/// Ce que vit la personne qui regarde.
pub(crate) enum Watching {
    /// Elle arrive.
    Begin { viewing: u64, device: String, told: Teller },
    /// Son navigateur parle à la caméra.
    Signal { viewing: u64, signal: Signal },
    /// Elle est partie.
    End { viewing: u64 },
}

pub(crate) struct Teller(mpsc::Sender<Told>);

/// Une caméra qui se montre à une personne. La disparition de cette valeur la ferme.
pub struct Call {
    viewing: u64,
    events: mpsc::Sender<Incoming>,
    told: mpsc::Receiver<Told>,
    servers: Vec<IceServer>,
}

impl Call {
    /// Demande à l'extension de montrer une caméra.
    pub(crate) async fn open(events: mpsc::Sender<Incoming>, device: String) -> Result<Self, WatchError> {
        /// Le numéro de chaque personne, unique même après une relance de l'extension.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let viewing = NEXT.fetch_add(1, Ordering::Relaxed);
        let (teller, told) = mpsc::channel(WAITING);
        // Créée avant la demande : une personne qui part pendant l'attente est annoncée aussi.
        let mut call = Self { viewing, events, told, servers: Vec::new() };
        call.say(Watching::Begin { viewing, device, told: Teller(teller) })?;
        match timeout(VIEW_TIME, call.told.recv()).await {
            Ok(Some(Told::Ready(servers))) => call.servers = servers,
            Ok(Some(Told::Failed(reason))) => return Err(WatchError::Refused(reason)),
            Ok(Some(Told::Signal(_)) | None) => return Err(WatchError::Stopped),
            Err(_) => return Err(WatchError::Unreachable),
        }
        Ok(call)
    }

    fn say(&self, watching: Watching) -> Result<(), WatchError> {
        self.events.try_send(Incoming::Watching(watching)).map_err(|_| WatchError::Stopped)
    }

    /// De quoi la joindre ensuite directement.
    pub fn servers(&self) -> &[IceServer] {
        &self.servers
    }

    /// Ce que dit la caméra. Peut être abandonné sans rien perdre.
    pub async fn next(&mut self) -> Result<Signal, WatchError> {
        loop {
            match self.told.recv().await.ok_or(WatchError::Stopped)? {
                Told::Signal(signal) => return Ok(signal),
                Told::Failed(reason) => return Err(WatchError::Refused(reason)),
                Told::Ready(_) => {}
            }
        }
    }

    /// Lui transmet ce que dit le navigateur, qui n'accepte jamais d'offre.
    pub fn send(&self, signal: Signal) -> Result<(), WatchError> {
        if matches!(signal, Signal::Answer { .. }) || !signal.is_short() {
            return Err(WatchError::Refused("ce navigateur répond de travers".into()));
        }
        self.say(Watching::Signal { viewing: self.viewing, signal })
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        // Une extension arrêtée n'a plus rien à fermer.
        let _ = self.say(Watching::End { viewing: self.viewing });
    }
}

/// Les personnes qui regardent, du côté de l'extension.
#[derive(Default)]
pub(crate) struct Viewings(BTreeMap<u64, Teller>);

impl Viewings {
    /// Ce que l'extension doit en savoir.
    pub(crate) fn follow(&mut self, watching: Watching) -> Option<types::Event> {
        Some(match watching {
            Watching::Begin { viewing, device, told } => {
                // Partie pendant que l'extension était occupée.
                if told.0.is_closed() {
                    return None;
                }
                self.0.insert(viewing, told);
                types::Event::Watched(types::Viewing { id: viewing, device })
            }
            Watching::Signal { viewing, signal } if self.0.contains_key(&viewing) => {
                types::Event::Signaled(types::Signaling { viewing, signal: signal.into() })
            }
            Watching::End { viewing } => {
                self.0.remove(&viewing)?;
                types::Event::Unwatched(viewing)
            }
            Watching::Signal { .. } => return None,
        })
    }

    pub(crate) fn ready(&self, viewing: u64, servers: Vec<live::IceServer>) {
        let servers = servers.into_iter().filter_map(IceServer::new).take(MAX_SERVERS).collect();
        self.tell(viewing, Told::Ready(servers));
    }

    pub(crate) fn signal(&self, viewing: u64, signal: types::Signal) {
        let signal = Signal::from(signal);
        if signal.is_short() && !matches!(signal, Signal::Offer { .. }) {
            self.tell(viewing, Told::Signal(signal));
        }
    }

    pub(crate) fn fail(&self, viewing: u64, reason: String) {
        self.tell(viewing, Told::Failed(reason));
    }

    fn tell(&self, viewing: u64, told: Told) {
        if let Some(Teller(teller)) = self.0.get(&viewing) {
            // La personne a pu partir entre-temps.
            let _ = teller.try_send(told);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn offer() -> Signal {
        Signal::Offer { sdp: "v=0".into() }
    }

    fn path(text: &str) -> Signal {
        Signal::Candidate {
            candidate: Candidate { candidate: text.into(), sdp_mid: Some("0".into()), sdp_m_line_index: Some(0) },
        }
    }

    async fn next(events: &mut mpsc::Receiver<Incoming>, viewings: &mut Viewings) -> Option<types::Event> {
        let Some(Incoming::Watching(watching)) = events.recv().await else { panic!("rien") };
        viewings.follow(watching)
    }

    #[tokio::test]
    async fn a_browser_and_a_camera_are_put_in_touch() {
        let (sender, mut events) = mpsc::channel(8);
        let mut viewings = Viewings::default();
        let server =
            |url: &str, name: &str| live::IceServer { url: url.into(), username: name.into(), credential: name.into() };
        let servers = [("turn:a:443", "u"), ("turn:b:443", ""), ("stun:c:443", ""), ("http://d", "")];
        let servers = servers.map(|(url, name)| server(url, name)).to_vec();
        let (call, ()) = tokio::join!(Call::open(sender, "C".into()), async {
            let Some(types::Event::Watched(asked)) = next(&mut events, &mut viewings).await else { panic!("rien") };
            assert_eq!(asked.device, "C");
            viewings.ready(asked.id, servers);
        });
        let mut call = call.unwrap();
        // Un relais sans mot de passe ferait refuser toute la liste par le navigateur.
        let expected = json!([{"urls": "turn:a:443", "username": "u", "credential": "u"}, {"urls": "stun:c:443"}]);
        assert_eq!(serde_json::to_value(call.servers()).unwrap(), expected);

        call.send(offer()).unwrap();
        assert!(call.send(Signal::Answer { sdp: "v=0".into() }).is_err());
        assert!(call.send(Signal::Offer { sdp: "a".repeat(MAX_SDP + 1) }).is_err());
        let heard = next(&mut events, &mut viewings).await;
        let Some(types::Event::Signaled(types::Signaling { viewing, signal })) = heard else { panic!("rien") };
        assert!(matches!(signal, types::Signal::Offer(sdp) if sdp == "v=0"));
        // Une offre de la caméra, ou un texte trop long, ne va pas au navigateur.
        viewings.signal(viewing, offer().into());
        viewings.signal(viewing, path(&"a".repeat(MAX_TEXT + 1)).into());
        viewings.signal(viewing, path("c").into());
        assert_eq!(call.next().await, Ok(path("c")));
        viewings.fail(viewing, "éteinte".into());
        assert_eq!(call.next().await, Err(WatchError::Refused("éteinte".into())));

        drop(call);
        let end = next(&mut events, &mut viewings).await;
        assert!(matches!(end, Some(types::Event::Unwatched(gone)) if gone == viewing));
        assert!(viewings.0.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_extension_is_given_up() {
        let (sender, mut events) = mpsc::channel(8);
        let mut viewings = Viewings::default();
        assert_eq!(Call::open(sender, "C".into()).await.err(), Some(WatchError::Unreachable));
        // Personne n'attend plus : l'extension n'en entend pas parler.
        assert!(next(&mut events, &mut viewings).await.is_none());
        assert!(next(&mut events, &mut viewings).await.is_none());
    }

    #[test]
    fn a_path_is_written_like_a_browser() {
        let text = json!({"type": "candidate", "candidate": {"candidate": "c", "sdpMid": "0", "sdpMLineIndex": 0}});
        assert_eq!(serde_json::to_value(path("c")).unwrap(), text);
        assert_eq!(serde_json::from_value::<Signal>(text).unwrap(), path("c"));
    }
}
