//! Le courtier MQTT de la maison. L'hôte garde la connexion et le mot de passe,
//! et chaque extension n'en voit que les sujets acceptés.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rumqttc::{AsyncClient, Event, EventLoop, MqttOptions, NetworkOptions, Packet, QoS};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::sleep;

use crate::runtime::bindings::genkano::extension::types;

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
/// Ce que le courtier peut envoyer sans couper la connexion.
const MAX_PACKET: usize = 32 * 1024 * 1024;
/// Ce qu'une extension reçoit : la liste des appareils d'une grande maison
/// dépasse le mébioctet, et doit tenir dans sa mémoire.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
/// Messages en attente d'envoi : une demande par appareil à la connexion.
const OUTGOING: usize = 4096;
/// Un courtier qui se tait deux fois plus longtemps est considéré comme coupé.
const KEEP_ALIVE: Duration = Duration::from_secs(5);
const MAX_FILTER: usize = 200;

/// Ce n'est pas un sujet MQTT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("un sujet MQTT a de 1 à {MAX_FILTER} caractères, « + » remplace un niveau et « # » tous les derniers")]
pub struct InvalidFilter;

/// Des sujets MQTT, où `+` remplace un niveau et `#` tous les suivants.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Filter(String);

impl TryFrom<String> for Filter {
    type Error = InvalidFilter;

    fn try_from(text: String) -> Result<Self, InvalidFilter> {
        let mut levels = text.split('/').peekable();
        let mut well_formed = true;
        while let Some(level) = levels.next() {
            well_formed &= match level {
                "+" => true,
                "#" => levels.peek().is_none(),
                level => !level.contains(['+', '#']),
            };
        }
        // Les sujets en « $ » appartiennent au courtier.
        let fits = !text.is_empty() && text.len() <= MAX_FILTER && !text.starts_with('$');
        if well_formed && fits && !text.contains(char::is_control) { Ok(Self(text)) } else { Err(InvalidFilter) }
    }
}

impl From<Filter> for String {
    fn from(filter: Filter) -> Self {
        filter.0
    }
}

impl Filter {
    /// Tout ce que `asked` désigne est déjà désigné ici. Un sujet simple est
    /// aussi un filtre.
    pub(crate) fn covers(&self, asked: &Self) -> bool {
        let mut asked = asked.0.split('/');
        for level in self.0.split('/') {
            let matched = match level {
                "#" => return true,
                "+" => asked.next().is_some_and(|asked| asked != "#"),
                level => asked.next() == Some(level),
            };
            if !matched {
                return false;
            }
        }
        asked.next().is_none()
    }

    /// Un seul sujet, où publier.
    pub(crate) fn is_topic(&self) -> bool {
        !self.0.contains(['+', '#'])
    }
}

/// Le courtier MQTT de la maison.
#[derive(Clone)]
pub struct Broker {
    /// Nom ou adresse.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Compte et mot de passe, si le courtier en demande.
    pub credentials: Option<(String, String)>,
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Broker").field("host", &self.host).field("port", &self.port).finish_non_exhaustive()
    }
}

/// La connexion d'une extension. Elle se ferme quand cette valeur disparaît.
pub(crate) struct Connection {
    client: AsyncClient,
    online: bool,
    task: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Connection {
    /// Joint le courtier, et recommence aussi longtemps qu'il le faut. `name`
    /// est unique sur le courtier.
    pub(crate) fn open(broker: Broker, name: String, label: Arc<str>, sender: mpsc::Sender<types::Event>) -> Self {
        let mut options = MqttOptions::new(name, broker.host, broker.port);
        options.set_keep_alive(KEEP_ALIVE).set_max_packet_size(MAX_PACKET, MAX_PACKET);
        if let Some((username, password)) = broker.credentials {
            options.set_credentials(username, password);
        }
        let (client, mut events) = AsyncClient::new(options, OUTGOING);
        // Une commande part tout de suite, sans attendre d'être groupée avec d'autres.
        let mut network = NetworkOptions::new();
        network.set_tcp_nodelay(true);
        events.set_network_options(network);
        Self { client, online: false, task: tokio::spawn(listen(events, label, sender)) }
    }

    /// Retient l'état annoncé à l'extension.
    pub(crate) fn seen(&mut self, event: &types::Event) {
        if let types::Event::Broker(online) = event {
            self.online = *online;
        }
    }

    pub(crate) fn is_online(&self) -> bool {
        self.online
    }

    pub(crate) fn subscribe(&self, Filter(filter): Filter) -> bool {
        self.client.try_subscribe(filter, QoS::AtLeastOnce).is_ok()
    }

    pub(crate) fn publish(&self, Filter(topic): Filter, payload: Vec<u8>) -> bool {
        self.client.try_publish(topic, QoS::AtLeastOnce, false, payload).is_ok()
    }
}

/// Transmet les messages du courtier et rétablit la connexion. Une extension
/// lente ralentit la lecture au lieu de perdre un message.
async fn listen(mut events: EventLoop, label: Arc<str>, sender: mpsc::Sender<types::Event>) {
    let mut retry = FIRST_RETRY;
    loop {
        let event = match events.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                tracing::info!(extension = %label, "connecté au courtier MQTT");
                retry = FIRST_RETRY;
                types::Event::Broker(true)
            }
            Ok(Event::Incoming(Packet::Publish(message))) => {
                if message.payload.len() > MAX_MESSAGE {
                    tracing::error!(extension = %label, topic = message.topic, "message MQTT trop gros, ignoré");
                    continue;
                }
                let (topic, retained) = (message.topic, message.retain);
                types::Event::Message(types::Message { topic, payload: message.payload.into(), retained })
            }
            Ok(_) => continue,
            Err(error) => {
                tracing::warn!(extension = %label, %error, "courtier MQTT injoignable, nouvel essai dans {} s", retry.as_secs());
                if sender.send(types::Event::Broker(false)).await.is_err() {
                    return;
                }
                sleep(retry).await;
                retry = (retry * 2).min(LONGEST_RETRY);
                continue;
            }
        };
        if sender.send(event).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(text: &str) -> Filter {
        text.to_owned().try_into().unwrap()
    }

    #[test]
    fn a_filter_covers_only_its_own_topics() {
        for (accepted, asked) in [
            ("z/#", "z/#"),
            ("z/#", "z"),
            ("z/#", "z/a/b"),
            ("z/#", "z/+/set"),
            ("z/+/set", "z/a/set"),
            ("z/+", "z/+"),
            ("#", "a/b"),
        ] {
            assert!(filter(accepted).covers(&filter(asked)), "{accepted} {asked}");
        }
        for (accepted, asked) in [
            ("z/#", "#"),
            ("z/#", "zz/a"),
            ("z/#", "+/a"),
            ("z/+", "z/#"),
            ("z/+", "z/a/b"),
            ("z/+", "z"),
            ("z/a", "z/+"),
            ("z/a", "z/a/b"),
        ] {
            assert!(!filter(accepted).covers(&filter(asked)), "{accepted} {asked}");
        }
    }

    #[test]
    fn a_filter_is_well_formed() {
        for wrong in ["", "a/#/b", "a#", "a/b+", "$SYS/#", "a\nb", &"a".repeat(MAX_FILTER + 1)] {
            assert!(Filter::try_from(wrong.to_owned()).is_err(), "{wrong}");
        }
        assert!(filter("a/b").is_topic() && !filter("a/+").is_topic());
    }

    #[test]
    fn a_password_never_reaches_the_log() {
        let credentials = Some(("maison".into(), "secret".into()));
        let broker = Broker { host: "pi".into(), port: 1883, credentials };
        assert!(!format!("{broker:?}").contains("secret"));
    }
}
