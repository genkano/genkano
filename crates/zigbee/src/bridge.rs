//! Suit l'état de Zigbee2MQTT à partir de ses messages, sans toucher au réseau.

use std::collections::BTreeMap;

use rusty_home_link::{Network, Request, RequestError};
use rusty_home_model::{Capability, Command, Device, DeviceId, Percent, State};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::exposes::{ACTION, Announced, Unit};
use crate::health::Watch;
use crate::network::{delay_ms, message, valid_name};

/// Ce qu'il faut faire après un message.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Zigbee2MQTT est joignable, ou non.
    Online(bool),
    /// La liste complète des appareils.
    Devices(Vec<Device>),
    /// Le réseau a changé.
    Network(Network),
    /// La valeur donnée par un appareil, même si elle est déjà connue : elle
    /// confirme peut-être une commande.
    State(DeviceId, State),
    /// Un appui sur un bouton.
    Action(DeviceId, String),
    /// L'appareil est joignable, ou non.
    Available(DeviceId, bool),
    /// Un message pour Zigbee2MQTT.
    Publish {
        /// Le sujet complet.
        topic: String,
        /// Le contenu, en JSON.
        payload: String,
    },
    /// Un sujet à suivre.
    Subscribe(String),
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande ne peut pas partir.
    Failed(u64, String),
    /// La réponse à une demande faite avec [`Bridge::request`].
    Answer(u64, Result<(), RequestError>),
    /// À écrire dans le journal.
    Warning(String),
}

/// Un appareil physique, avec un ou plusieurs appareils du modèle.
struct Linked {
    name: String,
    /// Ce que dit Zigbee2MQTT. Vrai tant qu'il ne suit pas la disponibilité.
    online: bool,
    /// Zigbee2MQTT contrôle sa présence.
    checked: bool,
    watch: Watch,
    /// La dernière disponibilité annoncée.
    announced: Option<bool>,
    /// Les valeurs ont été demandées depuis la dernière connexion.
    read: bool,
    units: Vec<Unit>,
}

/// Ce que l'on sait de Zigbee2MQTT et de ses appareils.
pub struct Bridge {
    base: String,
    online: Option<bool>,
    subscribed: bool,
    devices: Vec<Device>,
    /// Par adresse IEEE, qui survit à un changement de nom.
    nodes: BTreeMap<String, Linked>,
    network: Network,
    /// Les demandes sans réponse et leur échéance.
    requests: BTreeMap<u64, u64>,
}

/// Le début de `bridge/info`, qui contient aussi toute la configuration.
#[derive(Deserialize)]
struct Info {
    permit_join: bool,
    permit_join_end: Option<u64>,
    #[serde(default)]
    config: InfoConfig,
}

#[derive(Default, Deserialize)]
struct InfoConfig {
    #[serde(default)]
    availability: AvailabilityConfig,
}

#[derive(Default, Deserialize)]
struct AvailabilityConfig {
    #[serde(default)]
    enabled: bool,
}

#[derive(Deserialize)]
struct Response {
    status: String,
    transaction: Option<Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Availability {
    state: String,
}

impl Bridge {
    /// Un pont encore déconnecté. `base` est le réglage `base_topic` de Zigbee2MQTT.
    pub fn new(base: String) -> Self {
        Self {
            base,
            online: None,
            subscribed: false,
            devices: Vec::new(),
            nodes: BTreeMap::new(),
            network: Network::default(),
            requests: BTreeMap::new(),
        }
    }

    /// Les premiers sujets à suivre après une connexion au courtier.
    ///
    /// Les autres attendent la liste des appareils : un message reçu avant elle
    /// viendrait d'un appareil encore inconnu.
    pub fn connected(&mut self) -> Vec<Output> {
        self.subscribed = false;
        ["bridge/state", "bridge/devices"].map(|topic| Output::Subscribe(self.topic(topic))).into()
    }

    /// La connexion au courtier est perdue.
    pub fn disconnected(&mut self, now_ms: u64) -> Vec<Output> {
        self.set_online(false, now_ms)
    }

    /// Traite un message que le courtier avait gardé. Ses valeurs comptent,
    /// mais personne ne vient d'appuyer sur un bouton.
    pub fn retained(&mut self, topic: &str, payload: &[u8], now_ms: u64) -> Vec<Output> {
        self.receive(topic, payload, true, now_ms)
    }

    /// Traite un message du courtier. Un message inconnu est ignoré.
    pub fn message(&mut self, topic: &str, payload: &[u8], now_ms: u64) -> Vec<Output> {
        self.receive(topic, payload, false, now_ms)
    }

    fn receive(&mut self, topic: &str, payload: &[u8], retained: bool, now_ms: u64) -> Vec<Output> {
        let Some(topic) = topic.strip_prefix(&self.base).and_then(|topic| topic.strip_prefix('/')) else {
            return Vec::new();
        };
        match topic {
            "bridge/state" => match online(payload) {
                Some(online) => self.set_online(online, now_ms),
                None => Vec::new(),
            },
            "bridge/devices" => self.set_devices(payload, now_ms),
            "bridge/info" => self.set_info(payload, now_ms),
            topic if topic.starts_with("bridge/response/") => self.answer(payload),
            _ => {
                // Un nom peut contenir des barres : le nom complet passe d'abord.
                if let Some(address) = self.address(topic) {
                    let mut out = self.values(&address, payload, retained, now_ms);
                    out.extend(self.update_health(now_ms));
                    return out;
                }
                let node = topic.strip_suffix("/availability").and_then(|name| self.address(name));
                if let (Some(address), Some(online)) = (node, online(payload)) {
                    if let Some(node) = self.nodes.get_mut(&address) {
                        node.online = online;
                        node.checked = true;
                    }
                    let mut out = self.announce_availability();
                    out.extend(self.update_health(now_ms));
                    return out;
                }
                Vec::new()
            }
        }
    }

    /// Envoie une commande.
    pub fn command(&self, id: u64, device: &DeviceId, command: Command) -> Vec<Output> {
        match self.prepare(device, command) {
            Ok((publish, expected)) => vec![publish, Output::Sent(id, expected)],
            Err(reason) => vec![Output::Failed(id, reason)],
        }
    }

    /// Des demandes attendent une réponse.
    pub fn is_waiting(&self) -> bool {
        !self.requests.is_empty()
    }

    /// Fait échouer les demandes restées sans réponse et remarque les silences.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Output> {
        let unanswered = self.requests.extract_if(.., |_, deadline_ms| *deadline_ms <= now_ms);
        let mut out: Vec<_> =
            unanswered.map(|(request, _)| Output::Answer(request, Err(RequestError::NoAnswer))).collect();
        out.extend(self.update_health(now_ms));
        out
    }

    /// Envoie une demande sur le réseau. Une seule réponse portera `id`, qui ne
    /// doit jamais resservir, même après un redémarrage.
    pub fn request(&mut self, id: u64, request: &Request, now_ms: u64) -> Vec<Output> {
        if let Err(error) = self.check(request) {
            return vec![Output::Answer(id, Err(error))];
        }
        let Some((topic, payload)) = message(request, &transaction(id)) else {
            return vec![Output::Answer(id, Err(RequestError::Refused))];
        };
        self.requests.insert(id, now_ms.saturating_add(delay_ms(request)));
        vec![Output::Publish { topic: self.topic(&format!("bridge/request/{topic}")), payload: payload.to_string() }]
    }

    fn check(&self, request: &Request) -> Result<(), RequestError> {
        if self.online != Some(true) {
            return Err(RequestError::Offline);
        }
        let known = |address: &str| self.network.nodes.iter().any(|node| node.address == address);
        match request {
            Request::Open(_) | Request::Add(_) | Request::Link { .. } => Ok(()),
            Request::Rename { address, .. } | Request::Remove { address, .. } if !known(address) => {
                Err(RequestError::UnknownNode)
            }
            Request::Remove { .. } => Ok(()),
            Request::Rename { name, .. } if !valid_name(name) => Err(RequestError::InvalidName),
            Request::Rename { address, name } => {
                let taken = self.network.nodes.iter().any(|node| node.name == name.trim() && node.address != *address);
                if taken { Err(RequestError::NameTaken) } else { Ok(()) }
            }
        }
    }

    /// Lit une réponse. Celles d'un autre programme n'ont pas notre numéro.
    fn answer(&mut self, payload: &[u8]) -> Vec<Output> {
        let Ok(response) = serde_json::from_slice::<Response>(payload) else { return Vec::new() };
        let ours = self.requests.keys().copied().find(|&id| response.transaction == Some(transaction(id).into()));
        let Some(request) = ours else { return Vec::new() };
        self.requests.remove(&request);
        if response.status == "ok" {
            return vec![Output::Answer(request, Ok(()))];
        }
        let reason = response.error.unwrap_or_default();
        let warning = Output::Warning(format!("demande refusée par Zigbee2MQTT : {reason}"));
        vec![warning, Output::Answer(request, Err(RequestError::Refused))]
    }

    fn set_info(&mut self, payload: &[u8], now_ms: u64) -> Vec<Output> {
        let Ok(info) = serde_json::from_slice::<Info>(payload) else { return Vec::new() };
        // Un message conservé par le courtier peut dater d'avant la fermeture.
        let end = info.permit_join_end.filter(|&end| info.permit_join && end > now_ms);
        let availability = info.config.availability.enabled;
        let network =
            Network { open_until_ms: end, availability, nodes: self.network.nodes.clone(), ..Network::default() };
        self.set_network(network)
    }

    fn set_network(&mut self, network: Network) -> Vec<Output> {
        if self.network == network {
            return Vec::new();
        }
        self.network.clone_from(&network);
        vec![Output::Network(network)]
    }

    fn topic(&self, name: &str) -> String {
        format!("{}/{name}", self.base)
    }

    fn address(&self, name: &str) -> Option<String> {
        self.nodes.iter().find(|(_, node)| node.name == name).map(|(address, _)| address.clone())
    }

    fn set_online(&mut self, online: bool, now_ms: u64) -> Vec<Output> {
        if self.online.replace(online) == Some(online) {
            return Vec::new();
        }
        for node in self.nodes.values_mut() {
            if online {
                node.watch.restart(now_ms);
            } else {
                node.read = false;
            }
        }
        let mut out = vec![Output::Online(online)];
        if !online {
            // Zigbee2MQTT ferme le réseau en s'arrêtant et ne répondra plus.
            out.extend(self.set_network(Network { open_until_ms: None, ..self.network.clone() }));
            let lost = std::mem::take(&mut self.requests);
            out.extend(lost.into_keys().map(|request| Output::Answer(request, Err(RequestError::Offline))));
        }
        out.extend(self.announce_availability());
        out.extend(self.read_values());
        out
    }

    fn set_devices(&mut self, payload: &[u8], now_ms: u64) -> Vec<Output> {
        // Un appareil à la fois : décrits tous ensemble, ils prennent dix fois la
        // place de leur texte.
        let list: Vec<&RawValue> = match serde_json::from_slice(payload) {
            Ok(list) => list,
            Err(error) => {
                return vec![Output::Warning(format!("liste d'appareils illisible : {error}"))];
            }
        };
        let mut out = Vec::new();
        let mut old = std::mem::take(&mut self.nodes);
        let mut network = Network { nodes: Vec::new(), ..self.network };
        for value in list {
            let announced: Announced = match serde_json::from_str(value.get()) {
                Ok(announced) => announced,
                Err(error) => {
                    out.push(Output::Warning(format!("appareil illisible, ignoré : {error}")));
                    continue;
                }
            };
            let units = announced.units();
            // La santé suit plus bas, une fois l'appareil relié.
            network.nodes.extend(announced.node(&units));
            if units.is_empty() {
                continue;
            }
            let node = match old.remove(&announced.ieee_address) {
                // Les valeurs de nouvelles capacités restent à demander.
                Some(node) => {
                    let read = node.read && node.units == units;
                    Linked { name: announced.friendly_name, units, read, ..node }
                }
                None => {
                    let mut watch = Watch::default();
                    watch.restart(now_ms);
                    Linked {
                        name: announced.friendly_name,
                        online: true,
                        checked: false,
                        watch,
                        announced: None,
                        read: false,
                        units,
                    }
                }
            };
            self.nodes.insert(announced.ieee_address, node);
        }

        let devices: Vec<_> =
            self.nodes.values().flat_map(|node| &node.units).map(|unit| unit.device.clone()).collect();
        if !self.subscribed || devices != self.devices {
            self.devices.clone_from(&devices);
            out.push(Output::Devices(devices));
        }
        if !std::mem::replace(&mut self.subscribed, true) {
            out.push(Output::Subscribe(self.topic("#")));
        }
        self.check_health(&mut network, now_ms);
        out.extend(self.set_network(network));
        out.extend(self.announce_availability());
        out.extend(self.read_values());
        out
    }

    /// Annonce le réseau si la santé d'un appareil a changé. Un message
    /// ordinaire ne change rien et n'envoie donc rien.
    fn update_health(&mut self, now_ms: u64) -> Option<Output> {
        // Le silence de Zigbee2MQTT ne dit rien des appareils.
        if self.online != Some(true) {
            return None;
        }
        let mut network = std::mem::take(&mut self.network);
        let changed = self.check_health(&mut network, now_ms);
        self.network = network;
        changed.then(|| Output::Network(self.network.clone()))
    }

    /// Met à jour la santé dans `network` et indique si elle a changé.
    fn check_health(&self, network: &mut Network, now_ms: u64) -> bool {
        let mut changed = false;
        for node in &mut network.nodes {
            let Some(linked) = self.nodes.get(&node.address) else { continue };
            let health = linked.watch.health(linked.checked.then_some(linked.online), now_ms);
            changed |= std::mem::replace(&mut node.health, health) != health;
        }
        changed
    }

    /// Annonce la disponibilité des appareils pour qui elle a changé.
    fn announce_availability(&mut self) -> Vec<Output> {
        let Some(bridge) = self.online else { return Vec::new() };
        let mut out = Vec::new();
        for node in self.nodes.values_mut() {
            let available = bridge && node.online;
            if node.announced.replace(available) != Some(available) {
                out.extend(node.units.iter().map(|unit| Output::Available(unit.device.id.clone(), available)));
            }
        }
        out
    }

    /// Demande leurs valeurs aux appareils qui savent répondre. Zigbee2MQTT ne
    /// les renvoie pas de lui-même à la connexion.
    fn read_values(&mut self) -> Vec<Output> {
        if self.online != Some(true) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (address, node) in &mut self.nodes {
            if std::mem::replace(&mut node.read, true) {
                continue;
            }
            let channels = node.units.iter().flat_map(|unit| unit.channels.values());
            let names = channels.filter(|channel| channel.readable).map(|channel| channel.property.clone());
            let payload: Map<_, _> = names.map(|name| (name, Value::from(""))).collect();
            if !payload.is_empty() {
                let topic = format!("{}/{address}/get", self.base);
                out.push(Output::Publish { topic, payload: Value::from(payload).to_string() });
            }
        }
        out
    }

    /// Lit les valeurs publiées par un appareil.
    fn values(&mut self, address: &str, payload: &[u8], retained: bool, now_ms: u64) -> Vec<Output> {
        let Some(node) = self.nodes.get_mut(address) else { return Vec::new() };
        let Ok(payload) = serde_json::from_slice::<Map<String, Value>>(payload) else {
            // Un message vide efface l'ancien nom d'un appareil renommé.
            return Vec::new();
        };
        node.watch.read(&payload, retained, now_ms);
        let mut out = Vec::new();
        let action = payload.get(ACTION).and_then(Value::as_str).filter(|action| !retained && !action.is_empty());
        for unit in &node.units {
            let id = &unit.device.id;
            if let Some(action) = action.filter(|_| !unit.device.actions.is_empty()) {
                out.push(Output::Action(id.clone(), action.into()));
            }
            for (&capability, channel) in &unit.channels {
                let value = payload.get(&channel.property);
                let state = value.and_then(|value| channel.decode(capability, value));
                out.extend(state.map(|state| Output::State(id.clone(), state)));
            }
        }
        out
    }

    /// Le message à envoyer et la valeur attendue en retour.
    fn prepare(&self, device: &DeviceId, command: Command) -> Result<(Output, State), String> {
        if self.online != Some(true) {
            return Err("Zigbee2MQTT n'est pas joignable".into());
        }
        let found = self.nodes.iter().find_map(|(address, node)| {
            node.units.iter().find(|unit| unit.device.id == *device).map(|unit| (address, unit))
        });
        let (address, unit) = found.ok_or("l'appareil est inconnu")?;
        unit.device.accepts(command).map_err(|error| error.to_string())?;
        // Une luminosité nulle éteint la lampe, qui garde son dernier réglage.
        let command = match command {
            Command::SetBrightness(Percent::MIN) if unit.channels.contains_key(&Capability::Power) => {
                Command::SetPower(false)
            }
            command => command,
        };
        let capability = command.target_state().capability();
        let sent = unit.channels.get(&capability).and_then(|channel| {
            let value = channel.encode(command)?;
            // L'appareil peut arrondir : on attend la valeur qu'il a reçue.
            let expected = channel.decode(capability, &value)?;
            Some((channel, value, expected))
        });
        let (channel, value, expected) = sent.ok_or("l'appareil ne sait pas exécuter la commande")?;
        let payload = Value::from(Map::from_iter([(channel.property.clone(), value)])).to_string();
        Ok((Output::Publish { topic: format!("{}/{address}/set", self.base), payload }, expected))
    }
}

fn transaction(id: u64) -> String {
    format!("rusty-home-{id}")
}

/// Lit `{"state":"online"}`. Un message vide ou inconnu ne dit rien.
fn online(payload: &[u8]) -> Option<bool> {
    match serde_json::from_slice::<Availability>(payload).ok()?.state.as_str() {
        "online" => Some(true),
        "offline" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use rusty_home_link::Progress;

    use super::*;

    const DEVICES: &str = include_str!("../tests/devices.json");
    const LAMP: &str = "0x0000000000000001";

    fn id(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn percent(value: u8) -> Percent {
        Percent::new(value).unwrap()
    }

    /// Un pont en ligne qui connaît les appareils de l'exemple.
    fn ready() -> Bridge {
        let mut bridge = Bridge::new("z".into());
        bridge.connected();
        bridge.message("z/bridge/devices", DEVICES.as_bytes(), 0);
        bridge.message("z/bridge/state", br#"{"state":"online"}"#, 0);
        bridge
    }

    fn sent(out: &[Output]) -> Option<State> {
        out.iter().find_map(|output| match output {
            Output::Sent(_, expected) => Some(*expected),
            _ => None,
        })
    }

    fn states(out: &[Output]) -> Vec<State> {
        out.iter()
            .filter_map(|output| match output {
                Output::State(_, state) => Some(*state),
                _ => None,
            })
            .collect()
    }

    fn published(out: &[Output]) -> Vec<(&str, &str)> {
        out.iter()
            .filter_map(|output| match output {
                Output::Publish { topic, payload } => Some((topic.as_str(), payload.as_str())),
                _ => None,
            })
            .collect()
    }

    fn availability(out: &[Output]) -> Vec<(&str, bool)> {
        out.iter()
            .filter_map(|output| match output {
                Output::Available(device, online) => Some((device.as_str(), *online)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn values_are_asked_once_the_bridge_is_online() {
        let mut bridge = Bridge::new("z".into());
        bridge.connected();
        let out = bridge.message("z/bridge/devices", DEVICES.as_bytes(), 0);
        assert!(matches!(&out[0], Output::Devices(devices) if devices.len() == 10));
        assert_eq!(out[1], Output::Subscribe("z/#".into()));
        assert!(matches!(&out[2], Output::Network(network) if network.nodes.len() == 10));
        assert_eq!(out.len(), 3);

        let out = bridge.message("z/bridge/state", br#"{"state":"online"}"#, 0);
        assert_eq!(availability(&out).len(), 10);
        let lamp = (concat!("z/", "0x0000000000000001", "/get"), r#"{"brightness":"","color_temp":"","state":""}"#);
        assert!(published(&out).contains(&lamp));
        assert!(bridge.message("z/bridge/devices", DEVICES.as_bytes(), 0).is_empty());
    }

    #[test]
    fn a_name_may_contain_slashes() {
        let mut bridge = ready();
        let payload = br#"{"state":"ON","brightness":127,"color_temp":null,"linkquality":80}"#;
        let out = bridge.message("z/salon/plafonnier", payload, 5);
        let expected = [State::Power(true), State::Brightness(percent(50))].map(|state| Output::State(id(LAMP), state));
        assert_eq!(out, expected);
        let out = bridge.message("z/salon/plafonnier/availability", br#"{"state":"offline"}"#, 7);
        assert_eq!(availability(&out), [(LAMP, false)]);
    }

    #[test]
    fn a_command_says_what_the_device_will_answer() {
        let mut bridge = ready();
        let out = bridge.command(1, &id(LAMP), Command::SetBrightness(percent(40)));
        assert_eq!(published(&out), [("z/0x0000000000000001/set", r#"{"brightness":102}"#)]);
        assert_eq!(out[1], Output::Sent(1, State::Brightness(percent(40))));
        let answer = bridge.message("z/salon/plafonnier", br#"{"brightness":102}"#, 2);
        assert_eq!(states(&answer), [State::Brightness(percent(40))]);
    }

    #[test]
    fn zero_brightness_turns_the_lamp_off() {
        let out = ready().command(1, &id(LAMP), Command::SetBrightness(Percent::MIN));
        assert_eq!(published(&out)[0].1, r#"{"state":"OFF"}"#);
        assert_eq!(sent(&out), Some(State::Power(false)));
    }

    #[test]
    fn one_gang_is_not_the_other() {
        let mut bridge = ready();
        let right = id("0x0000000000000002/right");
        let out = bridge.command(1, &right, Command::SetPower(true));
        assert_eq!(published(&out), [("z/0x0000000000000002/set", r#"{"state_right":"ON"}"#)]);
        let out = bridge.message("z/couloir", br#"{"state_right":"ON"}"#, 2);
        assert_eq!(out, [Output::State(right, State::Power(true))]);
    }

    #[test]
    fn impossible_commands_fail_at_once() {
        let mut bridge = ready();
        let failed = |out: Vec<Output>| matches!(out[..], [Output::Failed(..)]);
        assert!(failed(bridge.command(1, &id("inconnu"), Command::SetPower(true))));
        assert!(failed(bridge.command(2, &id(LAMP), Command::SetLock(true))));
        bridge.disconnected(0);
        assert!(failed(bridge.command(3, &id(LAMP), Command::SetPower(true))));
    }

    #[test]
    fn values_are_asked_again_after_a_cut() {
        let mut bridge = ready();
        bridge.message("z/salon/plafonnier/availability", br#"{"state":"offline"}"#, 0);
        let out = bridge.disconnected(1);
        assert_eq!(out[0], Output::Online(false));
        assert_eq!(availability(&out).len(), 9);
        assert!(bridge.disconnected(2).is_empty());

        bridge.connected();
        bridge.message("z/bridge/devices", DEVICES.as_bytes(), 3);
        let out = bridge.message("z/bridge/state", br#"{"state":"online"}"#, 3);
        assert_eq!(availability(&out).len(), 9);
        assert!(!published(&out).is_empty());
    }

    #[test]
    fn a_renamed_device_keeps_its_identity() {
        let mut bridge = ready();
        bridge.message("z/salon/plafonnier", br#"{"state":"ON"}"#, 0);
        let out = bridge.message("z/bridge/devices", DEVICES.replace("salon/plafonnier", "lustre").as_bytes(), 1);
        assert!(matches!(&out[..], [Output::Devices(_), ..]));
        assert!(availability(&out).is_empty());
        assert_eq!(states(&bridge.message("z/lustre", br#"{"state":"ON"}"#, 2)), [State::Power(true)]);
        assert!(bridge.message("z/salon/plafonnier", b"", 3).is_empty());
    }

    fn network(out: &[Output]) -> Option<&Network> {
        out.iter().find_map(|output| match output {
            Output::Network(network) => Some(network),
            _ => None,
        })
    }

    fn answers(out: &[Output]) -> Vec<(u64, Result<(), RequestError>)> {
        out.iter()
            .filter_map(|output| match output {
                Output::Answer(request, result) => Some((*request, *result)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_network_opens_and_closes() {
        let mut bridge = ready();
        let out = bridge.request(7, &Request::Open(true), 0);
        assert_eq!(published(&out), [("z/bridge/request/permit_join", r#"{"time":254,"transaction":"rusty-home-7"}"#)]);
        let out = bridge.message("z/bridge/info", br#"{"permit_join":true,"permit_join_end":254000,"config":{}}"#, 5);
        assert_eq!(network(&out).unwrap().open_until_ms, Some(254_000));
        // Une autre interface a sa propre demande en cours.
        assert!(bridge.message("z/bridge/response/permit_join", br#"{"status":"ok","transaction":"7"}"#, 6).is_empty());
        let answer = br#"{"status":"ok","data":{"time":254},"transaction":"rusty-home-7"}"#;
        assert_eq!(answers(&bridge.message("z/bridge/response/permit_join", answer, 6)), [(7, Ok(()))]);
        assert!(bridge.message("z/bridge/response/permit_join", answer, 7).is_empty());
        let out = bridge.message("z/bridge/info", br#"{"permit_join":false}"#, 8);
        assert_eq!(network(&out).unwrap().open_until_ms, None);
        // Un vieux message conservé n'ouvre rien.
        let old = br#"{"permit_join":true,"permit_join_end":254000}"#;
        assert!(bridge.message("z/bridge/info", old, 254_001).is_empty());
    }

    #[test]
    fn a_new_device_is_followed_until_it_is_ready() {
        let mut bridge = ready();
        let progress = |out: &[Output]| {
            network(out).unwrap().nodes.iter().find(|node| node.address == "0x00000000000000fe").unwrap().progress
        };
        let list = |state: &str| DEVICES.replace("IN_PROGRESS", state);
        assert_eq!(bridge.network.nodes.last().unwrap().progress, Progress::Joining);
        assert_eq!(progress(&bridge.message("z/bridge/devices", list("FAILED").as_bytes(), 1)), Progress::Failed);
        let out = bridge.message("z/bridge/devices", list("SUCCESSFUL").as_bytes(), 2);
        assert_eq!(progress(&out), Progress::Unsupported);
        let gangs = bridge.network.nodes.iter().find(|node| node.name == "couloir").unwrap();
        assert_eq!((gangs.product.as_deref(), gangs.devices.len()), (Some("Tuya TS0012"), 2));
    }

    #[test]
    fn wrong_requests_never_leave() {
        let mut bridge = ready();
        let rename = |address: &str, name: &str| Request::Rename { address: address.into(), name: name.into() };
        for (request, error) in [
            (rename("0xabc", "a"), RequestError::UnknownNode),
            (rename(LAMP, "a#"), RequestError::InvalidName),
            (rename(LAMP, " porte "), RequestError::NameTaken),
            (Request::Remove { address: "0xabc".into(), force: true }, RequestError::UnknownNode),
        ] {
            assert_eq!(bridge.request(1, &request, 0), [Output::Answer(1, Err(error))]);
        }
        let out = bridge.request(2, &rename(LAMP, " salon/lustre "), 0);
        let payload = r#"{"from":"0x0000000000000001","to":"salon/lustre","transaction":"rusty-home-2"}"#;
        assert_eq!(published(&out), [("z/bridge/request/device/rename", payload)]);
        let refused = br#"{"status":"error","error":"no","data":{},"transaction":"rusty-home-2"}"#;
        let out = bridge.message("z/bridge/response/device/rename", refused, 1);
        assert_eq!(answers(&out), [(2, Err(RequestError::Refused))]);
    }

    #[test]
    fn every_request_gets_an_answer() {
        let mut bridge = ready();
        let remove = Request::Remove { address: LAMP.into(), force: false };
        bridge.request(1, &remove, 0);
        assert!(bridge.expire(10_000).is_empty());
        assert_eq!(answers(&bridge.expire(60_000)), [(1, Err(RequestError::NoAnswer))]);
        bridge.request(2, &remove, 0);
        assert_eq!(answers(&bridge.disconnected(1)), [(2, Err(RequestError::Offline))]);
        assert_eq!(answers(&bridge.request(3, &remove, 2)), [(3, Err(RequestError::Offline))]);
    }

    #[test]
    fn unreadable_messages_change_nothing() {
        let mut bridge = ready();
        for topic in [
            "z/bridge/devices",
            "z/bridge/state",
            "z/bridge/info",
            "z/bridge/response/x",
            "z/salon/plafonnier",
            "z/x",
            "autre/x",
            "z",
        ] {
            let out = bridge.message(topic, b"\xff{", 0);
            assert!(out.iter().all(|output| matches!(output, Output::Warning(_))), "{topic}");
        }
        assert_eq!(bridge.nodes.len(), 9);
    }

    #[test]
    fn a_button_press_is_an_event_each_time() {
        let mut bridge = ready();
        let press = br#"{"action":"brightness_move_up"}"#;
        for _ in 0..2 {
            let out = bridge.message("z/telecommande", press, 5);
            assert!(matches!(&out[..], [Output::Action(_, action)] if action == "brightness_move_up"), "{out:?}");
        }
        assert!(bridge.message("z/telecommande", br#"{"action":""}"#, 5).is_empty());
        assert!(bridge.message("z/meteo", press, 5).is_empty());
        assert!(bridge.retained("z/telecommande", press, 5).is_empty());
    }

    #[test]
    fn only_a_health_change_updates_the_network() {
        let mut bridge = ready();
        let health = |out: &[Output]| {
            network(out).map(|network| network.nodes.iter().find(|node| node.name == "meteo").unwrap().health)
        };
        let out = bridge.message("z/meteo", br#"{"battery":9,"linkquality":90}"#, 10);
        assert!(health(&out).unwrap().weak_battery);
        assert_eq!(health(&bridge.message("z/meteo", br#"{"battery":9,"linkquality":80}"#, 20)), None);
        // Une nouvelle liste garde la santé connue.
        bridge.message("z/bridge/devices", DEVICES.replace("volet", "store").as_bytes(), 25);
        assert!(bridge.network.nodes.iter().any(|node| node.name == "meteo" && node.health.weak_battery));

        let out = bridge.message("z/meteo/availability", br#"{"state":"offline"}"#, 30);
        let silent = health(&out).unwrap();
        assert_eq!((silent.silent, silent.last_heard_ms), (true, Some(20)));
    }

    #[test]
    fn a_long_silence_is_noticed_without_zigbee2mqtt() {
        const DAY: u64 = 24 * 60 * 60 * 1000;
        let mut bridge = ready();
        assert!(!bridge.network.availability);
        assert!(bridge.expire(DAY).is_empty());
        bridge.message("z/meteo", br#"{"temperature":20}"#, DAY);
        let silent = |out: &[Output]| network(out).unwrap().nodes.iter().filter(|node| node.health.silent).count();
        assert_eq!(silent(&bridge.expire(2 * DAY)), 8);
        // Après une coupure de Zigbee2MQTT, le silence repart de zéro.
        bridge.disconnected(2 * DAY);
        assert!(bridge.expire(9 * DAY).is_empty());
        bridge.message("z/bridge/state", br#"{"state":"online"}"#, 9 * DAY);
        assert_eq!(silent(&bridge.expire(9 * DAY)), 0);
        let info = br#"{"permit_join":false,"config":{"availability":{"enabled":true}}}"#;
        assert!(network(&bridge.message("z/bridge/info", info, 9 * DAY)).unwrap().availability);
    }
}
