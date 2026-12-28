//! Suit l'état du serveur Matter à partir de ses messages, sans toucher au réseau.

use std::collections::{BTreeMap, BTreeSet};

use rusty_home_link::{Commands, Health, Node, Progress, RequestError};
use rusty_home_model::{Command, CommandId, Device, DeviceId, DeviceStates, Event, EventKind};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Update;
use crate::buttons::{SWITCH, gesture};
use crate::network::{Network, Request, valid_name};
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

/// Ce que le client doit faire après un message.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Output {
    Update(Update),
    Send(String),
    /// La réponse à une demande faite avec [`Controller::request`].
    Answer {
        request: u64,
        result: Result<(), RequestError>,
    },
}

/// Un appareil physique et ce que Rusty Home en tire.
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
    Command(CommandId),
    Request { id: u64, adding: bool, deadline_ms: u64 },
}

#[derive(Default)]
pub(crate) struct Controller {
    online: Option<bool>,
    /// Commence chaque identifiant d'appareil. Change si le serveur Matter
    /// repart de zéro, et ses numéros avec lui.
    fabric: u64,
    bluetooth: bool,
    nodes: BTreeMap<u64, Linked>,
    states: BTreeMap<DeviceId, DeviceStates>,
    commands: Commands,
    last_message: u64,
    waiting: BTreeMap<u64, Waiting>,
    /// Ce qui a déjà été annoncé.
    devices: Option<Vec<Device>>,
    network: Network,
    available: BTreeMap<DeviceId, bool>,
}

/// Un message du serveur : une réponse, un événement ou sa présentation.
#[derive(Deserialize)]
struct Message {
    message_id: Option<String>,
    #[serde(default)]
    result: Value,
    error_code: Option<u64>,
    details: Option<String>,

    event: Option<String>,
    #[serde(default)]
    data: Value,

    compressed_fabric_id: Option<u64>,
    #[serde(flatten)]
    abilities: Abilities,
    schema_version: Option<u64>,
    min_supported_schema_version: Option<u64>,
}

#[derive(Default, Deserialize)]
struct Abilities {
    #[serde(default)]
    bluetooth_enabled: bool,
    #[serde(default)]
    ble_proxy_enabled: bool,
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
    /// La connexion au serveur est perdue.
    pub fn disconnected(&mut self, now_ms: u64) -> Vec<Output> {
        let lost = std::mem::take(&mut self.waiting);
        let mut out = self.set_online(false, now_ms);
        out.extend(lost.into_values().filter_map(|waiting| match waiting {
            Waiting::Request { id, .. } => Some(Output::Answer { request: id, result: Err(RequestError::Offline) }),
            Waiting::Nodes | Waiting::Command(_) => None,
        }));
        out
    }

    /// Traite un message du serveur. Un message inconnu est ignoré.
    pub fn message(&mut self, text: &str, now_ms: u64) -> Vec<Output> {
        let message: Message = match serde_json::from_str(text) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(%error, "message du serveur Matter illisible");
                return Vec::new();
            }
        };
        if let Some(event) = &message.event {
            return self.event(event, message.data, now_ms);
        }
        if let Some(id) = &message.message_id {
            let waiting = id.parse().ok().and_then(|id: u64| self.waiting.remove(&id));
            return waiting.map(|waiting| self.answer(waiting, message, now_ms)).unwrap_or_default();
        }
        let (Some(fabric), Some(newest)) = (message.compressed_fabric_id, message.schema_version) else {
            return Vec::new();
        };
        // Le serveur se présente dès la connexion.
        let oldest = message.min_supported_schema_version.unwrap_or_default();
        if !(oldest..=newest).contains(&SCHEMA) {
            tracing::error!(oldest, newest, "cette version du serveur Matter n'est pas prise en charge");
            return Vec::new();
        }
        if self.fabric != fabric {
            self.fabric = fabric;
            self.nodes.clear();
        }
        self.bluetooth = message.abilities.bluetooth_enabled || message.abilities.ble_proxy_enabled;
        vec![self.send(Waiting::Nodes, "start_listening", &json!({}))]
    }

    /// Envoie une commande. Son avancement arrive par des événements.
    pub fn command(&mut self, id: CommandId, device: DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let (action, expected) = match self.prepare(&device, command) {
            Ok((node, action, expected)) => (Some((node, action)), Ok(expected)),
            Err(reason) => (None, Err(reason)),
        };
        let events = self.commands.start(id, device, command, expected, now_ms);
        let sent = action.map(|(node, action)| match action {
            Action::Invoke { endpoint, cluster, command, payload, timed } => {
                let mut args = json!({
                    "node_id": node, "endpoint_id": endpoint, "cluster_id": cluster,
                    "command_name": command, "payload": payload,
                });
                if timed {
                    args["timed_request_timeout_ms"] = TIMED_MS.into();
                }
                self.send(Waiting::Command(id), "device_command", &args)
            }
            Action::Write { path: (endpoint, cluster, attribute), value } => {
                let path = format!("{endpoint}/{cluster}/{attribute}");
                let args = json!({"node_id": node, "attribute_path": path, "value": value});
                self.send(Waiting::Command(id), "write_attribute", &args)
            }
        });
        sent.into_iter().chain(events.into_iter().map(changed)).collect()
    }

    /// Abandonne ce qui attend depuis trop longtemps.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out: Vec<_> = self.commands.expire(now_ms).into_iter().map(changed).collect();
        let late = self.waiting.extract_if(.., |_, waiting| match waiting {
            Waiting::Request { deadline_ms, .. } => *deadline_ms <= now_ms,
            Waiting::Nodes | Waiting::Command(_) => false,
        });
        out.extend(late.filter_map(|(_, waiting)| match waiting {
            Waiting::Request { id, .. } => Some(Output::Answer { request: id, result: Err(RequestError::NoAnswer) }),
            Waiting::Nodes | Waiting::Command(_) => None,
        }));
        out
    }

    /// Envoie une demande sur le réseau. Une seule réponse portera `id`.
    pub fn request(&mut self, id: u64, request: Request, now_ms: u64) -> Vec<Output> {
        let refused = |error| vec![Output::Answer { request: id, result: Err(error) }];
        if self.online != Some(true) {
            return refused(RequestError::Offline);
        }
        let deadline_ms = now_ms.saturating_add(request.delay_ms());
        let adding = matches!(request, Request::Add(_));
        let node = |address: &str| address.parse().ok().filter(|node: &u64| self.nodes.contains_key(node));
        let (command, args) = match request {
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
            Request::Remove { address } => match node(&address) {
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

    fn answer(&mut self, waiting: Waiting, message: Message, now_ms: u64) -> Vec<Output> {
        let refused = message.error_code.is_some() || !written(&message.result);
        match waiting {
            Waiting::Nodes => {
                let Ok(list) = serde_json::from_value::<Vec<Value>>(message.result) else {
                    tracing::error!(details = message.details, "le serveur Matter refuse de donner ses appareils");
                    return Vec::new();
                };
                let mut old = std::mem::take(&mut self.nodes);
                for node in list {
                    self.set_node(node, &mut old, now_ms);
                }
                self.set_online(true, now_ms)
            }
            Waiting::Command(id) if refused => {
                tracing::warn!(details = message.details, "commande refusée par l'appareil Matter");
                let reason = "l'appareil a refusé la commande ou ne répond pas";
                self.commands.fail(id, reason, now_ms).into_iter().map(changed).collect()
            }
            Waiting::Command(id) => {
                // Un appareil déjà dans l'état voulu accepte, mais n'annonce aucun changement.
                let Some(device) = self.commands.device(id).cloned() else { return Vec::new() };
                let known: Vec<_> = self.states.get(&device).map(|states| states.iter().collect()).unwrap_or_default();
                let done = known.into_iter().flat_map(|state| self.commands.reported(&device, state, now_ms));
                done.map(changed).collect()
            }
            Waiting::Request { id, adding, .. } => {
                let result = match message.error_code {
                    None if !refused => Ok(()),
                    Some(NODE_NOT_EXISTS) => Err(RequestError::UnknownNode),
                    Some(INVALID_ARGUMENTS) if adding => Err(RequestError::InvalidCode),
                    code => {
                        // Les détails peuvent répéter le code d'association : ils restent hors du journal.
                        tracing::warn!(code, "demande refusée par le serveur Matter");
                        Err(RequestError::Refused)
                    }
                };
                vec![Output::Answer { request: id, result }]
            }
        }
    }

    fn event(&mut self, name: &str, data: Value, now_ms: u64) -> Vec<Output> {
        // Avant la première liste, le serveur peut déjà parler d'appareils encore inconnus.
        if self.online != Some(true) {
            return Vec::new();
        }
        match name {
            "node_added" | "node_updated" => {
                let mut old = std::mem::take(&mut self.nodes);
                self.set_node(data, &mut old, now_ms);
                old.append(&mut self.nodes);
                self.nodes = old;
                self.announce(now_ms)
            }
            "node_removed" => {
                let Some(node) = data.as_u64() else { return Vec::new() };
                self.nodes.remove(&node);
                self.announce(now_ms)
            }
            "attribute_updated" => {
                let Ok((node, path, value)) = serde_json::from_value::<(u64, String, Value)>(data) else {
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
                self.announce(now_ms)
            }
            "node_event" => {
                let Ok(event) = serde_json::from_value(data) else { return Vec::new() };
                self.pressed(&event, now_ms).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// Enregistre un appareil décrit en entier, en gardant ce que l'on savait de lui.
    fn set_node(&mut self, described: Value, old: &mut BTreeMap<u64, Linked>, now_ms: u64) {
        let Described { node_id, available, attributes } = match serde_json::from_value(described) {
            Ok(described) => described,
            Err(error) => {
                tracing::warn!(%error, "appareil Matter illisible, ignoré");
                return;
            }
        };
        let known = old.remove(&node_id);
        let linked = Linked {
            available,
            units: units(&prefix(self.fabric, node_id), &attributes),
            attributes,
            heard_ms: if available { Some(now_ms) } else { known.as_ref().and_then(|known| known.heard_ms) },
            last_event: known.and_then(|known| known.last_event),
        };
        self.nodes.insert(node_id, linked);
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
        let kind = EventKind::ActionTriggered(format!("{label}{gesture}"));
        Some(changed(Event { at_ms: now_ms, device: unit.device.id.clone(), kind }))
    }

    fn set_online(&mut self, online: bool, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        if self.online.replace(online) != Some(online) {
            out.push(Output::Update(Update::Online(online)));
        }
        out.extend(self.announce(now_ms));
        out
    }

    /// Annonce tout ce qui a changé depuis la dernière fois.
    fn announce(&mut self, now_ms: u64) -> Vec<Output> {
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
            out.push(Output::Update(Update::Devices(devices)));
        }
        let network = self.describe(online);
        if self.network != network {
            self.network.clone_from(&network);
            out.push(Output::Update(Update::Network(network)));
        }
        for node in self.nodes.values() {
            for unit in &node.units {
                let id = &unit.device.id;
                let event = |kind| Event { at_ms: now_ms, device: id.clone(), kind };
                let available = online && node.available && node.attributes.reachable(unit.bridged);
                if self.available.insert(id.clone(), available) != Some(available) {
                    out.push(changed(event(EventKind::AvailabilityChanged(available))));
                }
                let known = self.states.entry(id.clone()).or_default();
                for state in unit.states(&node.attributes) {
                    if known.set(state) {
                        out.push(changed(event(EventKind::StateChanged(state))));
                        out.extend(self.commands.reported(id, state, now_ms).into_iter().map(changed));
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
            }
        };
        Network { bluetooth: self.bluetooth, nodes: self.nodes.iter().map(node).collect() }
    }

    /// L'appareil physique, le message à lui envoyer et la valeur attendue en retour.
    fn prepare(&self, device: &DeviceId, command: Command) -> Result<(u64, Action, rusty_home_model::State), String> {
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
fn written(result: &Value) -> bool {
    let Some(results) = result.as_array() else { return true };
    results.iter().all(|result| result.get("Status").and_then(Value::as_u64).is_none_or(|status| status == 0))
}

fn changed(event: Event) -> Output {
    Output::Update(Update::Event(event))
}

#[cfg(test)]
mod tests {
    use rusty_home_model::{Celsius, CommandStatus, Percent, State};

    use super::*;
    use crate::network::Code;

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

    /// Un serveur en ligne qui connaît la lampe et le pont. Le prochain message
    /// porte le numéro 2.
    fn ready() -> (Controller, String) {
        let mut controller = Controller::default();
        controller.message(HELLO, 0);
        let out = controller.message(&reply(1, &nodes().into()), 0);
        assert_eq!(out[0], Output::Update(Update::Online(true)));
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

    fn events(out: &[Output]) -> Vec<&EventKind> {
        let events = out.iter().filter_map(|output| match output {
            Output::Update(Update::Event(event)) => Some(&event.kind),
            _ => None,
        });
        events.collect()
    }

    fn last_status(out: &[Output]) -> Option<&CommandStatus> {
        events(out).into_iter().rev().find_map(|kind| match kind {
            EventKind::CommandUpdated { status, .. } => Some(status),
            _ => None,
        })
    }

    fn network(out: &[Output]) -> Option<&Network> {
        out.iter().find_map(|output| match output {
            Output::Update(Update::Network(network)) => Some(network),
            _ => None,
        })
    }

    #[test]
    fn the_server_describes_its_devices() {
        let mut controller = Controller::default();
        assert_eq!(sent(&controller.message(HELLO, 0))[0]["command"], "start_listening");
        let out = controller.message(&reply(1, &nodes().into()), 0);
        assert!(matches!(&out[1], Output::Update(Update::Devices(devices)) if devices.len() == 6));
        let nodes = &network(&out).unwrap().nodes;
        assert_eq!((nodes[0].address.as_str(), nodes[0].product.as_deref()), ("1", Some("Rusty Lampe")));
        assert_eq!(nodes[1].devices.len(), 5);
        assert!(events(&out).contains(&&EventKind::AvailabilityChanged(true)));
        assert!(events(&out).contains(&&EventKind::StateChanged(State::Power(false))));
    }

    #[test]
    fn a_command_waits_for_the_device_not_for_the_server() {
        let (mut controller, lamp) = ready();
        let half = Command::SetBrightness(Percent::new(40).unwrap());
        let out = controller.command(CommandId(1), id(&lamp), half, 0);
        let args = &sent(&out)[0]["args"];
        assert_eq!((&args["command_name"], &args["payload"]["level"]), (&json!("MoveToLevelWithOnOff"), &json!(102)));
        assert_eq!(last_status(&out), Some(&CommandStatus::Sent));
        assert!(controller.message(&reply(2, &Value::Null), 1).is_empty());
        let out = controller.message(&event("attribute_updated", &json!([1, "1/8/0", 102])), 2);
        assert_eq!(last_status(&out), Some(&CommandStatus::Confirmed));
    }

    #[test]
    fn a_device_already_in_place_confirms() {
        let (mut controller, lamp) = ready();
        controller.command(CommandId(1), id(&lamp), Command::SetPower(false), 0);
        let out = controller.message(&reply(2, &Value::Null), 1);
        assert_eq!(last_status(&out), Some(&CommandStatus::Confirmed));
    }

    #[test]
    fn refusals_reach_the_person() {
        let (mut controller, lamp) = ready();
        let failed = |out: &[Output]| matches!(last_status(out), Some(CommandStatus::Failed { .. }));
        controller.command(CommandId(1), id(&lamp), Command::SetPower(true), 0);
        let error = json!({"message_id": "2", "error_code": 3, "details": "Node 1 is not ready"}).to_string();
        assert!(failed(&controller.message(&error, 1)));

        // L'écriture d'un réglage répond, même refusée.
        let heater = controller.devices.as_ref().unwrap()[1].id.clone();
        let hot = Command::SetTargetTemperature(Celsius::new(990).unwrap());
        let out = controller.command(CommandId(2), heater, hot, 0);
        assert_eq!(sent(&out)[0]["args"], json!({"node_id": 2, "attribute_path": "2/513/18", "value": 9900}));
        let path = json!({"EndpointId": 2, "ClusterId": 513, "AttributeId": 18});
        assert!(failed(&controller.message(&reply(3, &json!([{"Path": path, "Status": 135}])), 1)));

        assert!(failed(&controller.command(CommandId(3), id(&lamp), Command::SetLock(true), 0)));
        assert!(failed(&controller.command(CommandId(4), id("inconnu"), Command::SetPower(true), 0)));
        controller.disconnected(2);
        assert!(failed(&controller.command(CommandId(5), id(&lamp), Command::SetPower(true), 2)));
    }

    #[test]
    fn a_lock_gets_a_timed_command() {
        let (mut controller, _) = ready();
        let lock = controller.devices.as_ref().unwrap()[3].id.clone();
        let out = controller.command(CommandId(1), lock, Command::SetLock(false), 0);
        let args = &sent(&out)[0]["args"];
        assert_eq!((&args["command_name"], &args["timed_request_timeout_ms"]), (&json!("UnlockDoor"), &json!(5000)));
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
        assert_eq!(events(&out), [&EventKind::ActionTriggered("2_double".into())]);
        assert!(controller.message(&press(7, 20_000), 20_200).is_empty());
        // Un appui d'avant une coupure n'agit plus.
        assert!(controller.message(&press(8, 20_000), 40_000).is_empty());
    }

    #[test]
    fn a_cut_hides_the_devices_until_the_server_is_back() {
        let (mut controller, _) = ready();
        controller.request(9, Request::Remove { address: "1".into() }, 0);
        let out = controller.disconnected(1);
        assert_eq!(out[0], Output::Update(Update::Online(false)));
        assert_eq!(events(&out), [&EventKind::AvailabilityChanged(false); 6]);
        assert_eq!(out.last(), Some(&Output::Answer { request: 9, result: Err(RequestError::Offline) }));
        assert!(controller.disconnected(2).is_empty());

        controller.message(HELLO, 3);
        let out = controller.message(&reply(3, &nodes().into()), 3);
        assert_eq!(events(&out), [&EventKind::AvailabilityChanged(true); 6]);
        assert_eq!(out.len(), 7);
    }

    #[test]
    fn devices_come_and_go() {
        let (mut controller, _) = ready();
        let mut lamp = nodes().remove(0);
        lamp["available"] = false.into();
        let out = controller.message(&event("node_updated", &lamp), 5);
        assert_eq!(events(&out), [&EventKind::AvailabilityChanged(false)]);
        let health = network(&out).unwrap().nodes[0].health;
        assert_eq!((health.silent, health.last_heard_ms), (true, Some(0)));

        // Un pont signale lui-même un appareil disparu.
        let out = controller.message(&event("attribute_updated", &json!([2, "3/57/17", false])), 6);
        assert_eq!(events(&out), [&EventKind::AvailabilityChanged(false)]);

        let out = controller.message(&event("attribute_updated", &json!([1, "0/40/5", "Lustre"])), 7);
        assert!(matches!(&out[0], Output::Update(Update::Devices(devices)) if devices[0].name == "Lustre"));

        let out = controller.message(&event("node_removed", &json!(1)), 8);
        assert!(matches!(&out[0], Output::Update(Update::Devices(devices)) if devices.len() == 5));
        assert_eq!(network(&out).unwrap().nodes.len(), 1);

        lamp["node_id"] = 3.into();
        let out = controller.message(&event("node_added", &lamp), 9);
        assert!(matches!(&out[0], Output::Update(Update::Devices(devices)) if devices.len() == 6));
    }

    #[test]
    fn requests_are_checked_and_answered() {
        let (mut controller, _) = ready();
        let rename = |address: &str, name: &str| Request::Rename { address: address.into(), name: name.into() };
        for (request, error) in [
            (rename("9", "a"), RequestError::UnknownNode),
            (rename("1", " "), RequestError::InvalidName),
            (Request::Remove { address: "x".into() }, RequestError::UnknownNode),
        ] {
            assert_eq!(controller.request(1, request, 0), [Output::Answer { request: 1, result: Err(error) }]);
        }
        let add = Request::Add(Code::new("3497-011-2332").unwrap());
        let out = controller.request(2, add.clone(), 0);
        assert_eq!(sent(&out)[0]["args"], json!({"code": "34970112332", "network_only": true}));
        let answer = |result| [Output::Answer { request: 2, result }];
        let refused =
            r#"{"message_id":"2","error_code":8,"details":"Invalid pairing code","reason":"invalid-payload"}"#;
        assert_eq!(controller.message(refused, 1), answer(Err(RequestError::InvalidCode)));
        controller.request(2, add.clone(), 0);
        let lost = r#"{"message_id":"3","error_code":1,"details":"Commission failed","reason":"not-discovered"}"#;
        assert_eq!(controller.message(lost, 1), answer(Err(RequestError::Refused)));
        controller.request(2, add.clone(), 0);
        assert_eq!(controller.message(&reply(4, &nodes()[0]), 1), answer(Ok(())));
        controller.request(2, add, 0);
        assert_eq!(controller.expire(180_000), answer(Err(RequestError::NoAnswer)));
        assert!(controller.message(&reply(5, &nodes()[0]), 1).is_empty());
    }

    #[test]
    fn unreadable_messages_change_nothing() {
        let (mut controller, _) = ready();
        for text in ["", "{", "[]", "{}", r#"{"event":"node_added","data":{}}"#, r#"{"event":"autre","data":1}"#] {
            assert!(controller.message(text, 1).is_empty(), "{text}");
        }
        assert_eq!(controller.nodes.len(), 2);
        let old = HELLO.replace("\"min_supported_schema_version\":11", "\"min_supported_schema_version\":12");
        assert!(Controller::default().message(&old, 0).is_empty());
    }
}
