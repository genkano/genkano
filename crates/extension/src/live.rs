//! Les caméras montrées en direct.
//!
//! L'extension dit où rencontrer la caméra. L'hôte y mène la connexion : l'interface n'a
//! le droit de joindre aucun autre site. Il ne porte que les messages qui mettent le
//! navigateur et la caméra en relation, au format d'Amazon Kinesis Video Streams.
//! L'image va ensuite de l'une à l'autre (WebRTC), sans passer par ici.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures_util::{SinkExt, StreamExt};
use rustls::ClientConfig;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::oneshot;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use crate::Address;
use crate::network::{Prepared, TIMEOUT};
use crate::runtime::bindings::genkano::extension::{live, network, types};
use crate::stream::{Socket, greet};

/// Une ou deux demandes au service, de dix secondes au plus chacune.
pub(crate) const VIEW_TIME: Duration = Duration::from_secs(25);
const SEND: Duration = Duration::from_secs(10);
const MAX_SERVERS: usize = 10;
const MAX_TEXT: usize = 2_000;
/// Une description WebRTC fait quelques kilo-octets.
const MAX_SDP: usize = 48 * 1024;
/// Le nom de la caméra dans ce format.
const CAMERA: &str = "MASTER";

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
    /// Pour la caméra. Seul le navigateur fait une offre.
    fn written(self) -> Option<String> {
        let (action, body) = match self {
            Self::Offer { sdp } if sdp.len() <= MAX_SDP => ("SDP_OFFER", json!({"type": "offer", "sdp": sdp})),
            Self::Candidate { candidate } if candidate.candidate.len() <= MAX_TEXT => {
                ("ICE_CANDIDATE", serde_json::to_value(candidate).ok()?)
            }
            _ => return None,
        };
        let payload = BASE64_STANDARD.encode(body.to_string());
        Some(json!({"action": action, "messagePayload": payload, "recipientClientId": CAMERA}).to_string())
    }

    /// De la caméra. Le reste de ce qu'elle dit ne sert à rien ici.
    fn read(text: &str) -> Option<Self> {
        let message: Value = serde_json::from_str(text).ok()?;
        let body = BASE64_STANDARD.decode(message["messagePayload"].as_str()?).ok()?;
        match message["messageType"].as_str()? {
            "SDP_ANSWER" => {
                let body: Value = serde_json::from_slice(&body).ok()?;
                let sdp = body["sdp"].as_str().filter(|sdp| sdp.len() <= MAX_SDP)?;
                Some(Self::Answer { sdp: sdp.to_owned() })
            }
            "ICE_CANDIDATE" => {
                let candidate: Candidate = serde_json::from_slice(&body).ok()?;
                (candidate.candidate.len() <= MAX_TEXT).then_some(Self::Candidate { candidate })
            }
            _ => None,
        }
    }
}

/// Où rencontrer une caméra, vérifié.
#[derive(Debug)]
pub(crate) struct Meeting {
    asked: Prepared,
    servers: Vec<IceServer>,
}

impl Meeting {
    pub(crate) fn new(meeting: live::Meeting, allowed: &BTreeSet<Address>) -> Result<Self, WatchError> {
        let live::Meeting { url, servers } = meeting;
        let wrong = || WatchError::Refused("le service donne une adresse de caméra inattendue".into());
        // « ws » devient « http », et « wss » devient « https ».
        let url = url.strip_prefix("ws").map(|rest| format!("http{rest}")).ok_or_else(wrong)?;
        let asked = network::Request { method: network::Method::Get, url, headers: Vec::new(), body: Vec::new() };
        let asked = Prepared::try_from(asked).map_err(|_| wrong())?;
        if !allowed.iter().any(|one| one.covers(&asked.address)) {
            return Err(wrong());
        }
        Ok(Self { asked, servers: servers.into_iter().filter_map(IceServer::new).take(MAX_SERVERS).collect() })
    }

    pub(crate) async fn join(self, tls: Arc<ClientConfig>) -> Result<Call, WatchError> {
        let Self { asked, servers } = self;
        // L'adresse est signée : elle ne va pas dans le journal.
        let failed = |reason: String| {
            tracing::warn!(reason, "connexion d'une caméra impossible");
            WatchError::Unreachable
        };
        match timeout(TIMEOUT, greet(tls, asked)).await {
            Ok(Ok(socket)) => Ok(Call { socket, servers }),
            Ok(Err(error)) => Err(failed(error.to_string())),
            Err(_) => Err(failed("aucune réponse".into())),
        }
    }
}

/// Une caméra qui attend l'offre d'un navigateur.
pub struct Call {
    socket: Socket,
    servers: Vec<IceServer>,
}

impl Call {
    /// De quoi la joindre ensuite directement.
    pub fn servers(&self) -> &[IceServer] {
        &self.servers
    }

    /// Ce que dit la caméra, ou `None` après la coupure. Peut être abandonné sans rien
    /// perdre.
    pub async fn next(&mut self) -> Option<Signal> {
        loop {
            if let Message::Text(text) = self.socket.next().await?.ok()?
                && let Some(signal) = Signal::read(&text)
            {
                return Some(signal);
            }
        }
    }

    /// Lui transmet ce que dit le navigateur. Rend faux si c'est impossible.
    pub async fn send(&mut self, signal: Signal) -> bool {
        let Some(text) = signal.written() else { return false };
        matches!(timeout(SEND, self.socket.send(Message::text(text))).await, Ok(Ok(())))
    }
}

type Reply = oneshot::Sender<Result<Meeting, WatchError>>;

pub(crate) struct Viewing {
    pub(crate) device: String,
    pub(crate) reply: Reply,
}

/// Les personnes qui attendent une image.
#[derive(Default)]
pub(crate) struct Viewings {
    next: u64,
    waiting: BTreeMap<u64, Reply>,
}

impl Viewings {
    pub(crate) fn open(&mut self, Viewing { device, reply }: Viewing) -> types::Viewing {
        self.waiting.retain(|_, reply| !reply.is_closed());
        self.next += 1;
        self.waiting.insert(self.next, reply);
        types::Viewing { id: self.next, device }
    }

    pub(crate) fn answer(&mut self, viewing: u64, answer: Result<Meeting, WatchError>) {
        if let Some(reply) = self.waiting.remove(&viewing) {
            // La personne a pu partir entre-temps.
            let _ = reply.send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;
    use crate::network::{public_roots, tls};

    fn meeting(url: &str) -> live::Meeting {
        let server = |url: &str, username: &str| live::IceServer {
            url: url.into(),
            username: username.into(),
            credential: username.into(),
        };
        let servers =
            vec![server("turn:a:443", "u"), server("turn:b:443", ""), server("stun:c:443", ""), server("http://d", "")];
        live::Meeting { url: url.into(), servers }
    }

    fn allowed(address: &str) -> BTreeSet<Address> {
        serde_json::from_value(json!([address])).unwrap()
    }

    #[test]
    fn a_camera_is_met_only_where_the_manifest_says() {
        let service = allowed("https://kinesisvideo.us-west-2.amazonaws.com");
        let signed = "wss://m-1.kinesisvideo.us-west-2.amazonaws.com/?X-Amz-ChannelARN=arn%3Aaws&X-Amz-Signature=a";
        let met = Meeting::new(meeting(signed), &service).unwrap();
        assert_eq!(met.asked.parts().0.as_str(), signed.replacen("wss", "https", 1));
        let servers = json!([{"urls": "turn:a:443", "username": "u", "credential": "u"}, {"urls": "stun:c:443"}]);
        assert_eq!(serde_json::to_value(met.servers).unwrap(), servers);
        for wrong in ["ws://m-1.kinesisvideo.us-west-2.amazonaws.com", "wss://a.example", "https://a.example", "ws", ""]
        {
            assert!(Meeting::new(meeting(wrong), &service).is_err(), "{wrong}");
        }
    }

    #[tokio::test]
    async fn a_browser_and_a_camera_are_put_in_touch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut say = async |kind: &str, body: Value| {
                let payload = BASE64_STANDARD.encode(body.to_string());
                let text = json!({"messageType": kind, "messagePayload": payload}).to_string();
                socket.send(Message::text(text)).await.unwrap();
                socket.next().await.unwrap().unwrap().into_text().unwrap()
            };
            let offer: Value = serde_json::from_str(&say("GO_AWAY", Value::Null).await).unwrap();
            assert_eq!((&offer["action"], &offer["recipientClientId"]), (&json!("SDP_OFFER"), &json!("MASTER")));
            let body = BASE64_STANDARD.decode(offer["messagePayload"].as_str().unwrap()).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"type": "offer", "sdp": "v=0"}));
            say("SDP_ANSWER", json!({"type": "answer", "sdp": "v=1"})).await;
            say("ICE_CANDIDATE", json!({"candidate": "c", "sdpMid": "0", "sdpMLineIndex": 0})).await;
        });
        let met =
            Meeting::new(meeting(&format!("ws://{address}/?a=b")), &allowed(&format!("http://{address}"))).unwrap();
        let mut call = met.join(tls(public_roots()).unwrap()).await.unwrap();
        assert_eq!(call.servers().len(), 2);
        // Une page ne parle pas à la place de la caméra.
        assert!(!call.send(Signal::Answer { sdp: "v=0".into() }).await);
        assert!(call.send(Signal::Offer { sdp: "v=0".into() }).await);
        assert_eq!(call.next().await, Some(Signal::Answer { sdp: "v=1".into() }));
        let path = json!({"type": "candidate", "candidate": {"candidate": "d", "sdpMid": "0", "sdpMLineIndex": 0}});
        assert!(call.send(serde_json::from_value(path).unwrap()).await);
        assert!(matches!(call.next().await, Some(Signal::Candidate { candidate }) if candidate.candidate == "c"));
        assert!(call.send(Signal::Offer { sdp: String::new() }).await);
        assert_eq!(call.next().await, None);
    }
}
