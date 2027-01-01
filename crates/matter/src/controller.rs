//! Suit l'état du serveur Matter à partir de ses messages, sans toucher au réseau.

use std::collections::{BTreeMap, BTreeSet};

use genkano_link::{Health, Network, Node, Progress, Request, RequestError};
use genkano_model::{Command, Device, DeviceId, DeviceStates, State};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::buttons::{SWITCH, gesture};
use crate::network::{delay_ms, valid_name};
use crate::units::{Action, Attributes, Described, Unit, is_structural, read_path, units};

/// La version des messages que ce programme connaît.
const SCHEMA: u64 = 11;
/// Le délai qu'une commande sensible accepte entre son annonce et son envoi.
const TIMED_MS: u64 = 5000;
/// Un geste plus vieux date d'avant une coupure : personne ne vient d'appuyer.
const FRESH_MS: u64 = 10_000;

/// Les refus du serveur Matter.
const NODE_NOT_EXISTS: u64 = 5;
const INVALID_ARGUMENTS: u64 = 8;

/// Ce qu'il faut faire après un message.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Le serveur Matter est joignable, ou non.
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
    /// Un message pour le serveur Matter. Il peut contenir un code
    /// d'association : il ne va pas dans le journal.
    Send(String),
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande ne peut pas partir, ou l'appareil l'a refusée.
    Failed(u64, String),
    /// La réponse à une demande faite avec [`Controller::request`].
    Answer(u64, Result<(), RequestError>),
    /// À écrire dans le journal.
    Warning(String),
}

/// Un appareil physique et ce que Genkano en tire.
struct Linked {
    available: bool,
    attributes: Attributes,
    units: Vec<Unit>,
    heard_ms: Option<u64>,
    /// Le dernier événement lu, pour ne pas le relire après une coupure.
    last_event: Option<u64>,
}

/// Ce que l'on attend du serveur.
enum Waiting {
    Nodes,
    Command { order: u64, device: DeviceId },
    Request { id: u64, adding: bool, deadline_ms: u64 },
}

/// L'état des appareils Matter, tel que leur serveur l'annonce.
#[derive(Default)]
pub struct Controller {
    online: Option<bool>,
    /// Commence chaque identifiant d'appareil. Change si le serveur Matter
    /// repart de zéro, et ses numéros avec lui.
    fabric: u64,
    bluetooth: bool,
    nodes: BTreeMap<u64, Linked>,
    states: BTreeMap<DeviceId, DeviceStates>,
    last_message: u64,
    waiting: BTreeMap<u64, Waiting>,
    /// Ce qui a déjà été annoncé.
    devices: Option<Vec<Device>>,
    network: Network,
    available: BTreeMap<DeviceId, bool>,
}

/// Un message du serveur : une réponse, un événement ou sa présentation. Son
/// contenu reste du texte jusqu'à ce que l'on sache le lire : celui d'une grande
/// maison dépasse le mébioctet.
#[derive(Deserialize)]
struct Message<'a> {
    message_id: Option<String>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error_code: Option<u64>,
    details: Option<String>,

    event: Option<String>,
    #[serde(borrow)]
    data: Option<&'a RawValue>,

    compressed_fabric_id: Option<u64>,
    #[serde(default)]
    bluetooth_enabled: bool,
    #[serde(default)]
    ble_proxy_enabled: bool,
    schema_version: Option<u64>,
    min_supported_schema_version: Option<u64>,
}

/// Lit une partie d'un message, si elle a la forme attendue.
fn read<'a, T: Deserialize<'a>>(part: Option<&'a RawValue>) -> Option<T> {
    serde_json::from_str(part?.get()).ok()
}

#[derive(Deserialize)]
struct NodeEvent {
    node_id: u64,
    endpoint_id: u16,
    cluster_id: u32,
    event_id: u64,
    event_number: u64,
    timestamp: u64,
    /// 1 pour une heure depuis l'époque Unix, 0 depuis le démarrage de l'appareil.
    timestamp_type: u8,
    #[serde(default)]
    data: Value,
}

impl Controller {
    /// La connexion au serveur est perdue, ou n'a pas pu être ouverte.
    pub fn disconnected(&mut self) -> Vec<Output> {
        let lost = std::mem::take(&mut self.waiting);
        let mut out = self.set_online(false);
        out.extend(lost.into_values().filter_map(|waiting| match waiting {
            Waiting::Request { id, .. } => Some(Output::Answer(id, Err(RequestError::Offline))),
            Waiting::Nodes | Waiting::Command { .. } => None,
        }));
        out
    }

    /// Traite un message du serveur. Un message inconnu est ignoré.
    pub fn message(&mut self, text: &str, now_ms: u64) -> Vec<Output> {
        let message: Message = match serde_json::from_str(text) {
            Ok(message) => message,
            Err(error) => {
                // L'erreur ne cite que la place et la forme, jamais le contenu.
                return vec![Output::Warning(format!("message du serveur Matter illisible : {error}"))];
            }
        };
        if let Some(event) = &message.event {
            return self.event(event, message.data, now_ms);
        }
        if let Some(id) = &message.message_id {
            let waiting = id.parse().ok().and_then(|id: u64| self.waiting.remove(&id));
            return waiting.map(|waiting| self.answer(waiting, &message, now_ms)).unwrap_or_default();
        }
        let (Some(fabric), Some(newest)) = (message.compressed_fabric_id, message.schema_version) else {
            return Vec::new();
        };
        // Le serveur se présente dès la connexion.
        let oldest = message.min_supported_schema_version.unwrap_or_default();
        if !(oldest..=newest).contains(&SCHEMA) {
            let reason = "cette version du serveur Matter n'est pas prise en charge";
            return vec![Output::Warning(format!("{reason} : messages {oldest} à {newest}, {SCHEMA} attendu"))];
        }
        if self.fabric != fabric {
            self.fabric = fabric;
            self.nodes.clear();
        }
        self.bluetooth = message.bluetooth_enabled || message.ble_proxy_enabled;
        vec![self.send(Waiting::Nodes, "start_listening", &json!({}))]
    }

    /// Prépare une commande, ou explique pourquoi elle ne peut pas partir. `order`
    /// revient dans [`Output::Sent`] ou [`Output::Failed`].
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command) -> Vec<Output> {
        let (node, action, expected) = match self.prepare(device, command) {
            Ok(prepared) => prepared,
            Err(reason) => return vec![Output::Failed(order, reason)],
        };
        let waiting = Waiting::Command { order, device: device.clone() };
        let sent = match action {
            Action::Invoke { endpoint, cluster, command, payload, timed } => {
                let mut args = json!({
                    "node_id": node, "endpoint_id": endpoint, "cluster_id": cluster,
                    "command_name": command, "payload": payload,
                });
                if timed {
                    args["timed_request_timeout_ms"] = TIMED_MS.into();
                }
                self.send(waiting, "device_command", &args)
            }
            Action::Write { path: (endpoint, cluster, attribute), value } => {
                let path = format!("{endpoint}/{cluster}/{attribute}");
                let args = json!({"node_id": node, "attribute_path": path, "value": value});
                self.send(waiting, "write_attribute", &args)
            }
        };
        vec![Output::Sent(order, expected), sent]
    }

    /// Une demande attend sa réponse. Il faut alors appeler [`Self::expire`]
    /// chaque seconde.
    pub fn is_waiting(&self) -> bool {
        self.waiting.values().any(|waiting| matches!(waiting, Waiting::Request { .. }))
    }

    /// Abandonne ce qui attend depuis trop longtemps.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Output> {
        let late = self.waiting.extract_if(.., |_, waiting| match waiting {
            Waiting::Request { deadline_ms, .. } => *deadline_ms <= now_ms,
            Waiting::Nodes | Waiting::Command { .. } => false,
        });
        let answer = |(_, waiting)| match waiting {
            Waiting::Request { id, .. } => Some(Output::Answer(id, Err(RequestError::NoAnswer))),
            Waiting::Nodes | Waiting::Command { .. } => None,
        };
        late.filter_map(answer).collect()
    }

    /// Envoie une demande sur le réseau. Une seule réponse portera `id`.
    pub fn request(&mut self, id: u64, request: Request, now_ms: u64) -> Vec<Output> {
        let refused = |error| vec![Output::Answer(id, Err(error))];
        if self.online != Some(true) {
            return refused(RequestError::Offline);
        }
        let deadline_ms = now_ms.saturating_add(delay_ms(&request));
        let adding = matches!(request, Request::Add(_));
        let node = |address: &str| address.parse().ok().filter(|node: &u64| self.nodes.contains_key(node));
        let (command, args) = match request {
            // Matter ajoute un appareil à la fois, avec son code.
            Request::Open(_) | Request::Pair { .. } | Request::Link { .. } => {
                return refused(RequestError::Refused);
            }
            Request::Add(code) => {
                ("commission_with_code", json!({"code": code.as_str(), "network_only": !self.bluetooth}))
            }
            Request::Rename { address, name } => match node(&address) {
                None => return refused(RequestError::UnknownNode),
                Some(_) if !valid_name(&name) => return refused(RequestError::InvalidName),
                Some(node) => {
                    ("write_attribute", json!({"node_id": node, "attribute_path": "0/40/5", "value": name.trim()}))
                }
            },
            Request::Remove { address, .. } => match node(&address) {
                None => return refused(RequestError::UnknownNode),
                Some(node) => ("remove_node", json!({"node_id": node})),
            },
        };
        vec![self.send(Waiting::Request { id, adding, deadline_ms }, command, &args)]
    }

    fn send(&mut self, waiting: Waiting, command: &str, args: &Value) -> Output {
        self.last_message += 1;
        self.waiting.insert(self.last_message, waiting);
        Output::Send(json!({"message_id": self.last_message.to_string(), "command": command, "args": args}).to_string())
    }

    fn answer(&mut self, waiting: Waiting, message: &Message, now_ms: u64) -> Vec<Output> {
        let refused = message.error_code.is_some() || !written(message.result);
        let details = || message.details.as_deref().unwrap_or("aucune raison donnée");
        match waiting {
            Waiting::Nodes => {
                let Some(list) = read::<Vec<&RawValue>>(message.result) else {
                    let reason = "le serveur Matter refuse de donner ses appareils";
                    return vec![Output::Warning(format!("{reason} : {}", details()))];
                };
                let mut old = std::mem::take(&mut self.nodes);
                let mut out: Vec<_> =
                    list.into_iter().filter_map(|node| self.set_node(node, &mut old, now_ms).err()).collect();
                out.extend(self.set_online(true));
                out
            }
            Waiting::Command { order, .. } if refused => {
                let warning = format!("commande refusée par l'appareil Matter : {}", details());
                let reason = "l'appareil a refusé la commande ou ne répond pas";
                vec![Output::Warning(warning), Output::Failed(order, reason.into())]
            }
            Waiting::Command { order, device } => {
                // Un appareil déjà dans l'état voulu accepte, mais n'annonce aucun changement.
                let known = self.states.get(&device).into_iter().flat_map(DeviceStates::iter);
                let mut out: Vec<_> = known.map(|state| Output::State(device.clone(), state)).collect();
                // Il peut aussi refuser parce qu'il y est déjà : la commande est alors déjà confirmée.
                if let Some(reason) = declined(message.result) {
                    out.push(Output::Warning(format!("commande refusée par l'appareil Matter : {reason}")));
                    out.push(Output::Failed(order, "l'appareil a refusé la commande".into()));
                }
                out
            }
            Waiting::Request { id, adding, .. } => {
                let mut out = Vec::new();
                let result = match message.error_code {
                    None if !refused => Ok(()),
                    Some(NODE_NOT_EXISTS) => Err(RequestError::UnknownNode),
                    Some(INVALID_ARGUMENTS) if adding => Err(RequestError::InvalidCode),
                    code => {
                        // Les détails peuvent répéter le code d'association : ils restent hors du journal.
                        let code = code.map_or_else(|| "sans code".to_owned(), |code| format!("code {code}"));
                        out.push(Output::Warning(format!("demande refusée par le serveur Matter, {code}")));
                        Err(RequestError::Refused)
                    }
                };
                out.push(Output::Answer(id, result));
                out
            }
        }
    }

    fn event(&mut self, name: &str, data: Option<&RawValue>, now_ms: u64) -> Vec<Output> {
        // Avant la première liste, le serveur peut déjà parler d'appareils encore inconnus.
        if self.online != Some(true) {
            return Vec::new();
        }
        match name {
            "node_added" | "node_updated" => {
                let mut old = std::mem::take(&mut self.nodes);
                let read = data.map_or(Ok(()), |data| self.set_node(data, &mut old, now_ms));
                old.append(&mut self.nodes);
                self.nodes = old;
                read.err().into_iter().chain(self.announce()).collect()
            }
            "node_removed" => {
                let Some(node) = read(data) else { return Vec::new() };
                self.nodes.remove(&node);
                self.announce()
            }
            "attribute_updated" => {
                let Some((node, path, value)) = read::<(u64, String, Value)>(data) else {
                    return Vec::new();
                };
                let (Some(path), Some(linked)) = (read_path(&path), self.nodes.get_mut(&node)) else {
                    return Vec::new();
                };
                linked.attributes.set(path, value);
                linked.heard_ms = Some(now_ms);
                if is_structural(path) {
                    linked.units = units(&prefix(self.fabric, node), &linked.attributes);
                }
                self.announce()
            }
            "node_event" => {
                let Some(event) = read(data) else { return Vec::new() };
                self.pressed(&event, now_ms).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// Enregistre un appareil décrit en entier, en gardant ce que l'on savait de lui.
    fn set_node(&mut self, described: &RawValue, old: &mut BTreeMap<u64, Linked>, now_ms: u64) -> Result<(), Output> {
        let Described { node_id, available, attributes } = serde_json::from_str(described.get())
            .map_err(|error| Output::Warning(format!("appareil Matter illisible, ignoré : {error}")))?;
        let known = old.remove(&node_id);
        let linked = Linked {
            available,
            units: units(&prefix(self.fabric, node_id), &attributes),
            attributes,
            heard_ms: if available { Some(now_ms) } else { known.as_ref().and_then(|known| known.heard_ms) },
            last_event: known.and_then(|known| known.last_event),
        };
        self.nodes.insert(node_id, linked);
        Ok(())
    }

    /// Un événement d'un appareil. Seuls ceux des boutons comptent.
    fn pressed(&mut self, event: &NodeEvent, now_ms: u64) -> Option<Output> {
        let node = self.nodes.get_mut(&event.node_id)?;
        node.heard_ms = Some(now_ms);
        if node.last_event.is_some_and(|last| event.event_number <= last) {
            return None;
        }
        node.last_event = Some(event.event_number);
        let old = event.timestamp_type == 1 && now_ms.saturating_sub(event.timestamp) > FRESH_MS;
        if event.cluster_id != SWITCH || old {
            return None;
        }
        let (unit, label) = node.units.iter().find_map(|unit| Some((unit, unit.buttons.get(&event.endpoint_id)?)))?;
        let gesture = gesture(node.attributes.features(event.endpoint_id, SWITCH), event.event_id, &event.data)?;
        Some(Output::Action(unit.device.id.clone(), format!("{label}{gesture}")))
    }

    fn set_online(&mut self, online: bool) -> Vec<Output> {
        let mut out = Vec::new();
        if self.online.replace(online) != Some(online) {
            out.push(Output::Online(online));
        }
        out.extend(self.announce());
        out
    }

    /// Annonce tout ce qui a changé depuis la dernière fois.
    fn announce(&mut self) -> Vec<Output> {
        let mut out = Vec::new();
        let online = self.online == Some(true);
        let devices = || self.nodes.values().flat_map(|node| &node.units).map(|unit| &unit.device);
        // Sans réponse du serveur, la liste vide ne voudrait rien dire.
        let same = self.devices.as_ref().is_some_and(|known| known.iter().eq(devices()));
        if online && !same {
            let devices: Vec<_> = devices().cloned().collect();
            let present: BTreeSet<_> = devices.iter().map(|device| &device.id).collect();
            self.states.retain(|id, _| present.contains(id));
            self.available.retain(|id, _| present.contains(id));
            self.devices = Some(devices.clone());
            out.push(Output::Devices(devices));
        }
        let network = self.describe(online);
        if self.network != network {
            self.network.clone_from(&network);
            out.push(Output::Network(network));
        }
        for node in self.nodes.values() {
            for unit in &node.units {
                let id = &unit.device.id;
                let available = online && node.available && node.attributes.reachable(unit.bridged);
                if self.available.insert(id.clone(), available) != Some(available) {
                    out.push(Output::Available(id.clone(), available));
                }
                let known = self.states.entry(id.clone()).or_default();
                for state in unit.states(&node.attributes) {
                    if known.set(state) {
                        out.push(Output::State(id.clone(), state));
                    }
                }
            }
        }
        out
    }

    /// Le silence du serveur ne dit rien des appareils : leur santé ne change
    /// que s'il répond.
    fn describe(&self, online: bool) -> Network {
        if !online {
            return self.network.clone();
        }
        let node = |(id, node): (&u64, &Linked)| {
            let (battery, weak_battery) = node.attributes.battery();
            Node {
                address: id.to_string(),
                name: node.attributes.name(),
                product: node.attributes.product(),
                progress: if node.units.is_empty() { Progress::Unsupported } else { Progress::Ready },
                devices: node.units.iter().map(|unit| unit.device.id.clone()).collect(),
                health: Health {
                    silent: !node.available,
                    last_heard_ms: node.heard_ms.filter(|_| !node.available),
                    battery,
                    weak_battery,
                    weak_link: false,
                },
                calls: Vec::new(),
            }
        };
        Network { bluetooth: self.bluetooth, nodes: self.nodes.iter().map(node).collect(), ..Network::default() }
    }

    /// L'appareil physique, le message à lui envoyer et la valeur attendue en retour.
    fn prepare(&self, device: &DeviceId, command: Command) -> Result<(u64, Action, State), String> {
        if self.online != Some(true) {
            return Err("le serveur Matter n'est pas joignable".into());
        }
        let found = self.nodes.iter().find_map(|(&id, node)| {
            node.units.iter().find(|unit| unit.device.id == *device).map(|unit| (id, node, unit))
        });
        let (id, node, unit) = found.ok_or("l'appareil est inconnu")?;
        unit.device.accepts(command).map_err(|error| error.to_string())?;
        let (action, expected) =
            unit.prepare(command, &node.attributes).ok_or("l'appareil ne sait pas exécuter la commande")?;
        Ok((id, action, expected))
    }
}

/// Le début des identifiants des appareils du modèle.
fn prefix(fabric: u64, node: u64) -> String {
    format!("matter-{fabric:016x}-{node}")
}

/// L'écriture d'un attribut rend un état par attribut, même refusée.
fn written(result: Option<&RawValue>) -> bool {
    let Some(results) = read::<Vec<Value>>(result) else { return true };
    results.iter().all(|result| result.get("Status").and_then(Value::as_u64).is_none_or(|status| status == 0))
}

/// Un aspirateur répond à une commande par son propre refus. Ce n'est pas une
/// erreur du serveur.
fn declined(result: Option<&RawValue>) -> Option<String> {
    let result: Value = read(result)?;
    let mode = result.get("status").and_then(Value::as_u64);
    let operation = result.pointer("/commandResponseState/errorStateId").and_then(Value::as_u64);
    let code = mode.or(operation).filter(|&code| code != 0)?;
    let texts = [result.get("statusText"), result.pointer("/commandResponseState/errorStateLabel")];
    let text = texts.into_iter().flatten().find_map(Value::as_str).unwrap_or_default();
    Some(format!("code {code} {text}").trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use genkano_link::Code;
    use genkano_model::{Celsius, Percent, Vacuum, VacuumOrder};

    use super::*;

    const NODES: &str = include_str!("../tests/nodes.json");
    /// Les messages ci-dessous viennent de matterjs-server 1.6.2.
    const HELLO: &str = r#"{"fabric_id":1,"compressed_fabric_id":9439773646696702120,"fabric_index":1,"schema_version":15,"min_supported_schema_version":11,"sdk_version":"matter-server/1.6.2","bluetooth_enabled":false,"ble_proxy_enabled":false}"#;

    fn id(name: &str) -> DeviceId {
        DeviceId::new(name).unwrap()
    }

    fn nodes() -> Vec<Value> {
        serde_json::from_str(NODES).unwrap()
    }

    fn reply(message: u64, result: &Value) -> String {
        json!({"message_id": message.to_string(), "result": result}).to_string()
    }

    fn event(name: &str, data: &Value) -> String {
        json!({"event": name, "data": data}).to_string()
    }

    /// Un serveur en ligne qui connaît la lampe, le pont et l'aspirateur. Le prochain message
    /// porte le numéro 2.
    fn ready() -> (Controller, String) {
        let mut controller = Controller::default();
        controller.message(HELLO, 0);
        let out = controller.message(&reply(1, &nodes().into()), 0);
        assert_eq!(out[0], Output::Online(true));
        let lamp = controller.devices.as_ref().unwrap()[0].id.to_string();
        (controller, lamp)
    }

    fn sent(out: &[Output]) -> Vec<Value> {
        let sent = out.iter().filter_map(|output| match output {
            Output::Send(text) => serde_json::from_str(text).ok(),
            _ => None,
        });
        sent.collect()
    }

    fn available(out: &[Output]) -> Vec<bool> {
        let available = out.iter().filter_map(|output| match output {
            Output::Available(_, available) => Some(*available),
            _ => None,
        });
        available.collect()
    }

    fn states(out: &[Output]) -> Vec<State> {
        let states = out.iter().filter_map(|output| match output {
            Output::State(_, state) => Some(*state),
            _ => None,
        });
        states.collect()
    }

    fn failed(out: &[Output], order: u64) -> bool {
        matches!(out.last(), Some(Output::Failed(failed, _)) if *failed == order)
    }

    fn network(out: &[Output]) -> Option<&Network> {
        out.iter().find_map(|output| match output {
            Output::Network(network) => Some(network),
            _ => None,
        })
    }

    #[test]
    fn the_server_describes_its_devices() {
        let mut controller = Controller::default();
        assert_eq!(sent(&controller.message(HELLO, 0))[0]["command"], "start_listening");
        let out = controller.message(&reply(1, &nodes().into()), 0);
        assert!(matches!(&out[1], Output::Devices(devices) if devices.len() == 7));
        let nodes = &network(&out).unwrap().nodes;
        assert_eq!((nodes[0].address.as_str(), nodes[0].product.as_deref()), ("1", Some("Rusty Lampe")));
        assert_eq!(nodes[1].devices.len(), 5);
        assert_eq!(available(&out), [true; 7]);
        assert!(states(&out).contains(&State::Power(false)));
    }

    #[test]
    fn a_command_waits_for_the_device_not_for_the_server() {
        let (mut controller, lamp) = ready();
        let half = State::Brightness(Percent::new(40).unwrap());
        let out = controller.command(1, &id(&lamp), Command::SetBrightness(Percent::new(40).unwrap()));
        let args = &sent(&out)[0]["args"];
        assert_eq!((&args["command_name"], &args["payload"]["level"]), (&json!("MoveToLevelWithOnOff"), &json!(102)));
        assert_eq!(out[0], Output::Sent(1, half));
        assert!(!states(&controller.message(&reply(2, &Value::Null), 1)).contains(&half));
        let out = controller.message(&event("attribute_updated", &json!([1, "1/8/0", 102])), 2);
        assert_eq!(states(&out), [half]);
    }

    #[test]
    fn a_device_already_in_place_says_so_again() {
        let (mut controller, lamp) = ready();
        controller.command(1, &id(&lamp), Command::SetPower(false));
        let out = controller.message(&reply(2, &Value::Null), 1);
        assert!(states(&out).contains(&State::Power(false)));
    }

    #[test]
    fn refusals_reach_the_person() {
        let (mut controller, lamp) = ready();
        controller.command(1, &id(&lamp), Command::SetPower(true));
        let error = json!({"message_id": "2", "error_code": 3, "details": "Node 1 is not ready"}).to_string();
        assert!(failed(&controller.message(&error, 1), 1));

        // L'écriture d'un réglage répond, même refusée.
        let heater = controller.devices.as_ref().unwrap()[1].id.clone();
        let hot = Command::SetTargetTemperature(Celsius::new(990).unwrap());
        let out = controller.command(2, &heater, hot);
        assert_eq!(sent(&out)[0]["args"], json!({"node_id": 2, "attribute_path": "2/513/18", "value": 9900}));
        let path = json!({"EndpointId": 2, "ClusterId": 513, "AttributeId": 18});
        assert!(failed(&controller.message(&reply(3, &json!([{"Path": path, "Status": 135}])), 1), 2));

        assert!(failed(&controller.command(3, &id(&lamp), Command::SetLock(true)), 3));
        assert!(failed(&controller.command(4, &id("inconnu"), Command::SetPower(true)), 4));
        controller.disconnected();
        assert!(failed(&controller.command(5, &id(&lamp), Command::SetPower(true)), 5));
    }

    #[test]
    fn a_lock_gets_a_timed_command() {
        let (mut controller, _) = ready();
        let lock = controller.devices.as_ref().unwrap()[3].id.clone();
        let out = controller.command(1, &lock, Command::SetLock(false));
        let args = &sent(&out)[0]["args"];
        assert_eq!((&args["command_name"], &args["timed_request_timeout_ms"]), (&json!("UnlockDoor"), &json!(5000)));
    }

    /// Les réponses viennent du vrai serveur et de l'aspirateur virtuel.
    #[test]
    fn a_vacuum_can_decline_an_order() {
        let (mut controller, _) = ready();
        let vacuum = controller.devices.as_ref().unwrap()[6].id.clone();
        let done = json!({"status": 0, "statusText": ""});
        let out = controller.command(1, &vacuum, Command::SetVacuum(VacuumOrder::Clean));
        assert_eq!(out[0], Output::Sent(1, State::Vacuum(Vacuum::Cleaning)));
        assert_eq!(sent(&out)[0]["args"]["payload"], json!({"newMode": 2}));
        assert!(!failed(&controller.message(&reply(2, &done), 1), 1));
        let out = controller.message(&event("attribute_updated", &json!([3, "1/97/4", 1])), 2);
        assert_eq!(states(&out), [State::Vacuum(Vacuum::Cleaning)]);

        for (order, answer) in [
            (2, json!({"status": 1, "statusText": "Unsupported mode: 9"})),
            (3, json!({"commandResponseState": {"errorStateID": 3, "errorStateId": 3}})),
        ] {
            controller.command(order, &vacuum, Command::SetVacuum(VacuumOrder::Clean));
            let out = controller.message(&reply(order + 1, &answer), 3);
            // S'il y est déjà, sa valeur confirme la commande avant le refus.
            assert!(states(&out).contains(&State::Vacuum(Vacuum::Cleaning)));
            assert!(failed(&out, order));
        }
    }

    #[test]
    fn a_press_counts_once() {
        let (mut controller, _) = ready();
        let press = |number: u64, at: u64| {
            let data = json!({"previousPosition": 1, "totalNumberOfPressesCounted": 2});
            event(
                "node_event",
                &json!({"node_id": 2, "endpoint_id": 11, "cluster_id": 59, "event_id": 6, "event_number": number,
                    "priority": 1, "timestamp": at, "timestamp_type": 1, "data": data}),
            )
        };
        let out = controller.message(&press(7, 20_000), 20_100);
        assert!(matches!(&out[..], [Output::Action(_, action)] if action == "2_double"));
        assert!(controller.message(&press(7, 20_000), 20_200).is_empty());
        // Un appui d'avant une coupure n'agit plus.
        assert!(controller.message(&press(8, 20_000), 40_000).is_empty());
    }

    #[test]
    fn a_cut_hides_the_devices_until_the_server_is_back() {
        let (mut controller, _) = ready();
        controller.request(9, Request::Remove { address: "1".into(), force: false }, 0);
        let out = controller.disconnected();
        assert_eq!(out[0], Output::Online(false));
        assert_eq!(available(&out), [false; 7]);
        assert_eq!(out.last(), Some(&Output::Answer(9, Err(RequestError::Offline))));
        assert!(controller.disconnected().is_empty());

        controller.message(HELLO, 3);
        let out = controller.message(&reply(3, &nodes().into()), 3);
        assert_eq!(available(&out), [true; 7]);
        assert_eq!(out.len(), 8);
    }

    #[test]
    fn devices_come_and_go() {
        let (mut controller, _) = ready();
        let mut lamp = nodes().remove(0);
        lamp["available"] = false.into();
        let out = controller.message(&event("node_updated", &lamp), 5);
        assert_eq!(available(&out), [false]);
        let health = network(&out).unwrap().nodes[0].health;
        assert_eq!((health.silent, health.last_heard_ms), (true, Some(0)));

        // Un pont signale lui-même un appareil disparu.
        let out = controller.message(&event("attribute_updated", &json!([2, "3/57/17", false])), 6);
        assert_eq!(available(&out), [false]);

        let out = controller.message(&event("attribute_updated", &json!([1, "0/40/5", "Lustre"])), 7);
        assert!(matches!(&out[0], Output::Devices(devices) if devices[0].name == "Lustre"));

        let out = controller.message(&event("node_removed", &json!(1)), 8);
        assert!(matches!(&out[0], Output::Devices(devices) if devices.len() == 6));
        assert_eq!(network(&out).unwrap().nodes.len(), 2);

        lamp["node_id"] = 4.into();
        let out = controller.message(&event("node_added", &lamp), 9);
        assert!(matches!(&out[0], Output::Devices(devices) if devices.len() == 7));
    }

    #[test]
    fn requests_are_checked_and_answered() {
        let (mut controller, _) = ready();
        let rename = |address: &str, name: &str| Request::Rename { address: address.into(), name: name.into() };
        for (request, error) in [
            (rename("9", "a"), RequestError::UnknownNode),
            (rename("1", " "), RequestError::InvalidName),
            (Request::Remove { address: "x".into(), force: false }, RequestError::UnknownNode),
            (Request::Open(true), RequestError::Refused),
        ] {
            assert_eq!(controller.request(1, request, 0), [Output::Answer(1, Err(error))]);
        }
        let add = Request::Add(Code::new("3497-011-2332").unwrap());
        let out = controller.request(2, add.clone(), 0);
        assert_eq!(sent(&out)[0]["args"], json!({"code": "34970112332", "network_only": true}));
        assert!(controller.is_waiting());
        let answer = |result| Some(Output::Answer(2, result));
        let refused =
            r#"{"message_id":"2","error_code":8,"details":"Invalid pairing code","reason":"invalid-payload"}"#;
        assert_eq!(controller.message(refused, 1).pop(), answer(Err(RequestError::InvalidCode)));
        controller.request(2, add.clone(), 0);
        let lost = r#"{"message_id":"3","error_code":1,"details":"Commission failed","reason":"not-discovered"}"#;
        assert_eq!(controller.message(lost, 1).pop(), answer(Err(RequestError::Refused)));
        controller.request(2, add.clone(), 0);
        assert_eq!(controller.message(&reply(4, &nodes()[0]), 1).pop(), answer(Ok(())));
        controller.request(2, add, 0);
        assert_eq!(controller.expire(180_000).pop(), answer(Err(RequestError::NoAnswer)));
        assert!(controller.message(&reply(5, &nodes()[0]), 1).is_empty());
    }

    #[test]
    fn unreadable_messages_change_nothing() {
        let (mut controller, _) = ready();
        for text in ["", "{", "[]", "{}", r#"{"event":"node_added","data":{}}"#, r#"{"event":"autre","data":1}"#] {
            let out = controller.message(text, 1);
            assert!(out.iter().all(|output| matches!(output, Output::Warning(_))), "{text}");
        }
        assert_eq!(controller.nodes.len(), 3);
        let old = HELLO.replace("\"min_supported_schema_version\":11", "\"min_supported_schema_version\":12");
        assert!(matches!(&Controller::default().message(&old, 0)[..], [Output::Warning(_)]));
    }
}
