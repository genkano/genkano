use std::collections::{BTreeMap, BTreeSet};

use rusty_home_link::{Call, Health, Network, Node, Progress, Request, RequestError};
use rusty_home_model::{Capability, Command, Device, DeviceId, DeviceStates, State};
use serde::{Deserialize, Serialize};

use crate::calls::{Action, is_name, written};
use crate::entity::{Entity, Unit, shortened, units};
use crate::protocol::{
    ACTION, ACTION_ANSWER, DEVICE_INFO, DEVICE_INFO_ANSWER, FOLLOW_ACTIONS, FOLLOW_IMPORTS, FOLLOW_STATES, IMPORT,
    IMPORTED, LIST_DONE, LIST_ENTITIES,
};
use crate::wire::{Writer, fields};

/// Les entités gardées d'un appareil. L'hôte en accepte autant.
const MAX_ENTITIES: usize = 200;
/// Les noms qu'un appareil peut appeler. L'hôte en accepte autant.
const MAX_CALLS: usize = 200;
const NAME_MAX: usize = 120;

/// Ce qu'il faut faire après un message.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// La liste des appareils ESPHome est connue.
    Online(bool),
    /// La liste complète des appareils.
    Devices(Vec<Device>),
    /// Les appareils physiques ont changé.
    Network(Network),
    /// La valeur donnée par un appareil, même si elle est déjà connue : elle
    /// confirme peut-être une commande.
    State(DeviceId, State),
    /// L'appareil est joignable, ou non.
    Available(DeviceId, bool),
    /// Un message pour un appareil physique.
    Send {
        /// Son adresse.
        board: String,
        /// Le numéro du message.
        kind: u32,
        /// Le contenu.
        payload: Vec<u8>,
    },
    /// La commande est partie, et l'appareil devrait annoncer cette valeur.
    Sent(u64, State),
    /// La commande ne peut pas partir.
    Failed(u64, String),
    /// Un écran commande un autre appareil de la maison.
    Command(DeviceId, Command),
    /// La réponse à une demande faite avec [`Controller::request`].
    Answer(u64, Result<(), RequestError>),
    /// Ce que rend [`Controller::saved`] a changé.
    Save,
    /// À écrire dans le journal.
    Warning(String),
}

/// La maison, pour répondre aux écrans.
pub trait House {
    /// L'appareil existe.
    fn knows(&self, device: &DeviceId) -> bool;
    /// Ses dernières valeurs.
    fn states(&self, device: &DeviceId) -> DeviceStates;
}

/// Ce qui est gardé d'un appareil physique d'un démarrage à l'autre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    name: String,
    product: Option<String>,
    /// Les noms des appareils secondaires, par numéro.
    parts: BTreeMap<u32, String>,
    entities: Vec<Entity>,
    /// Les noms qu'il appelle, et l'appareil choisi pour y répondre.
    calls: BTreeMap<String, Option<DeviceId>>,
}

#[derive(Default)]
struct Board {
    kept: Kept,
    online: bool,
    heard_ms: Option<u64>,
    /// Les entités reçues, jusqu'à la fin de la liste.
    listing: Option<Vec<Entity>>,
    units: Vec<Unit>,
    states: BTreeMap<DeviceId, DeviceStates>,
    /// Les valeurs de la maison qu'il suit, et la dernière envoyée.
    imports: BTreeMap<(String, String), Option<String>>,
}

/// Suit les appareils ESPHome à partir de leurs messages.
#[derive(Default)]
pub struct Controller {
    boards: BTreeMap<String, Board>,
    /// Ce qui était connu avant de recevoir la liste des appareils.
    remembered: BTreeMap<String, Kept>,
    listed: bool,
}

fn send(board: &str, kind: u32, payload: Vec<u8>) -> Output {
    Output::Send { board: board.to_owned(), kind, payload }
}

impl Board {
    fn new(address: &str, kept: Kept) -> Self {
        let mut board = Self { kept, ..Self::default() };
        board.arrange(address);
        board
    }

    fn arrange(&mut self, address: &str) {
        let name = if self.kept.name.is_empty() { address } else { &self.kept.name };
        self.units = units(address, name, &self.kept.parts, &self.kept.entities);
        self.states.retain(|id, _| self.units.iter().any(|unit| unit.device.id == *id));
    }

    /// Envoie les valeurs de la maison que l'écran suit et qui ont changé.
    /// `only` limite la recherche à un appareil.
    fn refresh(&mut self, address: &str, only: Option<&DeviceId>, house: &impl House) -> Vec<Output> {
        let mut out = Vec::new();
        if !self.online {
            return out;
        }
        for ((name, attribute), last) in &mut self.imports {
            let Some(device) = self.kept.calls.get(name).and_then(Option::as_ref) else {
                // Un nom libéré ne montre plus son ancienne valeur.
                if only.is_none() && last.take().is_some() && attribute.is_empty() {
                    out.push(imported(address, name, attribute, "unavailable"));
                }
                continue;
            };
            if only.is_some_and(|only| only != device) {
                continue;
            }
            let value = written(name, attribute, &house.states(device));
            if let Some(value) = value.filter(|value| last.as_ref() != Some(value)) {
                out.push(imported(address, name, attribute, &value));
                *last = Some(value);
            }
        }
        out
    }

    /// Retient un nom que l'appareil appelle. Rend vrai s'il est nouveau.
    fn calls(&mut self, name: &str) -> bool {
        let known = self.kept.calls.contains_key(name);
        if known || !is_name(name) || self.kept.calls.len() >= MAX_CALLS {
            return false;
        }
        self.kept.calls.insert(name.to_owned(), None);
        true
    }
}

fn imported(address: &str, name: &str, attribute: &str, value: &str) -> Output {
    send(address, IMPORTED, Writer::default().text(1, name).text(2, value).text(3, attribute).done())
}

impl Controller {
    /// Reprend ce que [`saved`](Self::saved) a rendu. Une mémoire illisible est
    /// oubliée : chaque appareil se décrit de nouveau en revenant.
    pub fn new(saved: &[u8]) -> Self {
        Self { remembered: serde_json::from_slice(saved).unwrap_or_default(), ..Self::default() }
    }

    /// Ce qu'il faut garder d'un démarrage à l'autre. Les noms choisis pour un
    /// écran passent avant le reste s'il manque de place : `most` est en octets.
    pub fn saved(&self, most: usize) -> Vec<u8> {
        let all: BTreeMap<_, _> = self.boards.iter().map(|(address, board)| (address, board.kept.clone())).collect();
        let written = serde_json::to_vec(&all).unwrap_or_default();
        if written.len() <= most {
            return written;
        }
        let less = |mut kept: Kept| {
            kept.entities.clear();
            kept
        };
        let all: BTreeMap<_, _> = all.into_iter().map(|(address, kept)| (address, less(kept))).collect();
        serde_json::to_vec(&all).unwrap_or_default()
    }

    /// Reçoit la liste complète des appareils physiques.
    pub fn boards(&mut self, addresses: Vec<String>) -> Vec<Output> {
        let first = !std::mem::replace(&mut self.listed, true);
        let wanted: BTreeSet<_> = addresses.into_iter().collect();
        self.boards.retain(|address, _| wanted.contains(address));
        for address in wanted {
            let kept = self.remembered.remove(&address).unwrap_or_default();
            self.boards.entry(address.clone()).or_insert_with(|| Board::new(&address, kept));
        }
        let mut out = self.announce();
        for unit in self.boards.values().filter(|board| !board.online).flat_map(|board| &board.units) {
            out.push(Output::Available(unit.device.id.clone(), false));
        }
        out.push(Output::Save);
        if first {
            out.push(Output::Online(true));
        }
        out
    }

    /// Un appareil physique est joint, ou perdu.
    pub fn link(&mut self, address: &str, online: bool, now_ms: u64) -> Vec<Output> {
        let Some(board) = self.boards.get_mut(address) else { return Vec::new() };
        let was = std::mem::replace(&mut board.online, online);
        board.listing = None;
        board.imports.clear();
        if online {
            board.heard_ms = Some(now_ms);
            return vec![
                send(address, DEVICE_INFO, Vec::new()),
                send(address, LIST_ENTITIES, Vec::new()),
                Output::Network(self.network()),
            ];
        }
        let mut out: Vec<_> = board.units.iter().map(|unit| Output::Available(unit.device.id.clone(), false)).collect();
        if was {
            board.heard_ms = Some(now_ms);
        }
        out.push(Output::Network(self.network()));
        out
    }

    /// Reçoit un message d'un appareil physique.
    pub fn message(
        &mut self,
        address: &str,
        kind: u32,
        payload: &[u8],
        now_ms: u64,
        house: &impl House,
    ) -> Vec<Output> {
        let Some(board) = self.boards.get_mut(address) else { return Vec::new() };
        board.heard_ms = Some(now_ms);
        match kind {
            DEVICE_INFO_ANSWER => {
                let Some(fields) = fields(payload) else { return damaged(address) };
                let text = |wanted| {
                    let value = fields.iter().rfind(|(field, _)| *field == wanted).map(|(_, value)| value.text());
                    value.map(|text| shortened(text.trim(), NAME_MAX)).filter(|text| !text.is_empty())
                };
                board.kept.name = text(13).or_else(|| text(2)).unwrap_or_default();
                // Un projet publié porte sa marque et son modèle, sinon il reste la carte.
                board.kept.product = text(8).map(|project| project.replace('.', " ")).or_else(|| {
                    let made: Vec<_> = [text(12), text(6)].into_iter().flatten().collect();
                    (!made.is_empty()).then(|| made.join(" "))
                });
                let parts = fields.iter().filter(|(field, _)| *field == 20).filter_map(|(_, value)| {
                    let part = crate::wire::fields(value.bytes())?;
                    let find = |wanted| part.iter().find(|(field, _)| *field == wanted).map(|(_, value)| *value);
                    Some((u32::try_from(find(1)?.number()).ok()?, shortened(&find(2)?.text(), NAME_MAX)))
                });
                board.kept.parts = parts.collect();
                Vec::new()
            }
            LIST_DONE => {
                let Some(listing) = board.listing.take().or_else(|| board.online.then(Vec::new)) else {
                    return Vec::new();
                };
                board.kept.entities = listing;
                board.arrange(address);
                let ready: Vec<_> =
                    board.units.iter().map(|unit| Output::Available(unit.device.id.clone(), true)).collect();
                let mut out = self.announce();
                out.extend(ready);
                out.push(Output::Save);
                out.extend([FOLLOW_STATES, FOLLOW_ACTIONS, FOLLOW_IMPORTS].map(|kind| send(address, kind, Vec::new())));
                out
            }
            IMPORT => {
                let Some(fields) = fields(payload) else { return damaged(address) };
                let find = |wanted| fields.iter().find(|(field, _)| *field == wanted).map(|(_, value)| *value);
                let text = |wanted| find(wanted).map(|value| value.text()).unwrap_or_default();
                let (name, attribute) = (text(1), text(2));
                if !is_name(&name) || attribute.len() > NAME_MAX || board.imports.len() >= 2 * MAX_CALLS {
                    return Vec::new();
                }
                let fresh = board.calls(&name);
                board.imports.insert((name, attribute), None);
                let mut out = board.refresh(address, None, house);
                if fresh {
                    out.extend([Output::Save, Output::Network(self.network())]);
                }
                out
            }
            ACTION => self.act(address, payload, house),
            _ => {
                if let Some(entity) = Entity::read(kind, payload) {
                    let listing = board.listing.get_or_insert_default();
                    if listing.len() < MAX_ENTITIES {
                        listing.push(entity);
                    }
                    return Vec::new();
                }
                board.values(kind, payload)
            }
        }
    }

    /// Une valeur de la maison a changé : les écrans qui la suivent la reçoivent.
    pub fn changed(&mut self, device: &DeviceId, house: &impl House) -> Vec<Output> {
        self.boards.iter_mut().flat_map(|(address, board)| board.refresh(address, Some(device), house)).collect()
    }

    /// Un écran veut agir sur la maison.
    fn act(&mut self, address: &str, payload: &[u8], house: &impl House) -> Vec<Output> {
        let Some(board) = self.boards.get_mut(address) else { return Vec::new() };
        let action = match Action::read(payload) {
            None => return damaged(address),
            Some(Ok(action)) if action.is_event => return Vec::new(),
            Some(Ok(action)) => action,
            Some(Err(template)) => {
                let template = shortened(&template, NAME_MAX);
                return vec![Output::Warning(format!("{} : calcul non compris, « {template} »", board.kept.name))];
            }
        };
        let targets = action.targets();
        let mut out = Vec::new();
        let mut fresh = false;
        let mut done = !targets.is_empty();
        for name in targets {
            fresh |= board.calls(&name);
            let Some(device) = board.kept.calls.get(&name).cloned().flatten() else {
                done = false;
                continue;
            };
            match action.commands(&house.states(&device)) {
                Some(commands) => {
                    out.extend(commands.into_iter().map(|command| Output::Command(device.clone(), command)));
                }
                None => {
                    done = false;
                    let action = shortened(action.name(), NAME_MAX);
                    out.push(Output::Warning(format!("{} : action non comprise, « {action} »", board.kept.name)));
                }
            }
        }
        if action.id != 0 {
            let answer = Writer::default().number(1, action.id).number(2, done);
            let answer = if done { answer } else { answer.text(3, "Rusty Home ne peut pas le faire") };
            out.push(send(address, ACTION_ANSWER, answer.done()));
        }
        if fresh {
            out.extend([Output::Save, Output::Network(self.network())]);
        }
        out
    }

    /// Prépare une commande pour un appareil.
    pub fn command(&mut self, order: u64, device: &DeviceId, command: Command) -> Vec<Output> {
        match self.prepare(device, command) {
            Ok(outputs) => {
                let mut outputs = outputs;
                if let Some(Output::Sent(number, _)) = outputs.first_mut() {
                    *number = order;
                }
                outputs
            }
            Err(reason) => vec![Output::Failed(order, reason.into())],
        }
    }

    fn prepare(&self, device: &DeviceId, command: Command) -> Result<Vec<Output>, &'static str> {
        let found = self.boards.iter().find_map(|(address, board)| {
            board.units.iter().find(|unit| unit.device.id == *device).map(|unit| (address, board, unit))
        });
        let (address, board, unit) = found.ok_or("l'appareil est inconnu")?;
        if !board.online {
            return Err("l'appareil ESPHome n'est pas joignable");
        }
        unit.device.accepts(command).map_err(|_| "l'appareil ne sait pas exécuter la commande")?;
        let entities = unit.entities.iter().filter_map(|at| board.kept.entities.get(*at));
        let (kind, payload, expected) = entities
            .filter_map(|entity| entity.prepare(command))
            .next()
            .ok_or("l'appareil ne sait pas exécuter la commande")?;
        let mut out = vec![Output::Sent(0, expected), send(address, kind, payload)];
        // Déjà dans l'état voulu, il accepte mais n'annonce aucun changement.
        let known = board.states.get(device).and_then(|states| states.get(expected.capability()));
        out.extend(known.filter(|known| *known == expected).map(|known| Output::State(device.clone(), known)));
        Ok(out)
    }

    /// Répond à une demande d'un administrateur.
    pub fn request(&mut self, id: u64, request: Request, house: &impl House) -> Vec<Output> {
        let refused = |error| vec![Output::Answer(id, Err(error))];
        let Request::Link { address, name, device } = request else {
            // L'hôte ajoute et retire les appareils, et leur nom vient de leur micrologiciel.
            return refused(RequestError::Refused);
        };
        let Some(board) = self.boards.get_mut(&address) else { return refused(RequestError::UnknownNode) };
        let Some(chosen) = board.kept.calls.get_mut(&name) else { return refused(RequestError::InvalidName) };
        if device.as_ref().is_some_and(|device| !house.knows(device)) {
            return refused(RequestError::UnknownDevice);
        }
        *chosen = device;
        let mut out = board.refresh(&address, None, house);
        out.extend([Output::Save, Output::Network(self.network()), Output::Answer(id, Ok(()))]);
        out
    }

    fn announce(&self) -> Vec<Output> {
        let units = self.boards.values().flat_map(|board| &board.units);
        vec![Output::Devices(units.map(|unit| unit.device.clone()).collect()), Output::Network(self.network())]
    }

    fn network(&self) -> Network {
        let node = |(address, board): (&String, &Board)| {
            let battery = board.states.values().find_map(|states| match states.get(Capability::Battery)? {
                State::Battery(level) => Some(level),
                _ => None,
            });
            let Kept { name, product, calls, .. } = &board.kept;
            Node {
                address: address.clone(),
                name: if name.is_empty() { address.clone() } else { name.clone() },
                product: product.clone(),
                progress: Progress::Ready,
                devices: board.units.iter().map(|unit| unit.device.id.clone()).collect(),
                health: Health {
                    silent: !board.online,
                    last_heard_ms: board.heard_ms.filter(|_| !board.online),
                    battery,
                    ..Health::default()
                },
                calls: calls.iter().map(|(name, device)| Call { name: name.clone(), device: device.clone() }).collect(),
            }
        };
        Network { availability: true, nodes: self.boards.iter().map(node).collect(), ..Network::default() }
    }
}

impl Board {
    fn values(&mut self, kind: u32, payload: &[u8]) -> Vec<Output> {
        let known = self.kept.entities.iter().any(|entity| entity.state_kind() == kind);
        let Some(fields) = fields(payload).filter(|_| known) else { return Vec::new() };
        let get = |wanted| fields.iter().rfind(|(field, _)| *field == wanted).map(|(_, value)| *value);
        let key = get(1).map_or(0, |value| value.fixed());
        let mut out = Vec::new();
        for (at, entity) in self.kept.entities.iter().enumerate() {
            let part = get(entity.state_part()).map_or(0, |value| value.number());
            if entity.state_kind() != kind || entity.key != key || u64::from(entity.part) != part {
                continue;
            }
            let Some(unit) = self.units.iter().find(|unit| unit.entities.contains(&at)) else { continue };
            let id = &unit.device.id;
            let known = self.states.entry(id.clone()).or_default();
            for state in entity.states(&fields) {
                known.set(state);
                out.push(Output::State(id.clone(), state));
            }
        }
        out
    }
}

fn damaged(address: &str) -> Vec<Output> {
    vec![Output::Warning(format!("message illisible de l'appareil ESPHome {address}"))]
}

#[cfg(test)]
mod tests {
    use rusty_home_model::{Color, Hue, Percent};

    use super::*;

    const MAC: &str = "7c:9e:bd:00:11:22";
    const SCREEN: &str = "7c:9e:bd:00:11:33";

    #[derive(Default)]
    struct Rooms(BTreeMap<DeviceId, DeviceStates>);

    impl House for Rooms {
        fn knows(&self, device: &DeviceId) -> bool {
            self.0.contains_key(device)
        }

        fn states(&self, device: &DeviceId) -> DeviceStates {
            self.0.get(device).cloned().unwrap_or_default()
        }
    }

    impl Rooms {
        fn put(&mut self, device: &DeviceId, state: State) {
            self.0.entry(device.clone()).or_default().set(state);
        }
    }

    fn id(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn color(hue: u16) -> Color {
        Color { hue: Hue::new(hue).unwrap(), saturation: Percent::MAX }
    }

    fn entity(key: u32, name: &str) -> Writer {
        Writer::default().fixed(2, key).text(3, name)
    }

    fn pair(field: u8, key: &str, value: &str) -> Vec<u8> {
        let pair = Writer::default().text(1, key).text(2, value).done();
        [vec![field << 3 | 2, pair.len() as u8], pair].concat()
    }

    fn call(service: &str, target: &str, number: u32) -> Vec<u8> {
        [Writer::default().text(1, service).number(6, number).done(), pair(2, "entity_id", target)].concat()
    }

    fn devices(outputs: &[Output]) -> Vec<Device> {
        let mut lists = outputs.iter().filter_map(|output| match output {
            Output::Devices(devices) => Some(devices.clone()),
            _ => None,
        });
        lists.next_back().expect("une liste d'appareils")
    }

    /// Un appareil avec une lampe de couleur, une prise et deux mesures.
    fn described() -> (Controller, Vec<Output>) {
        let mut controller = Controller::default();
        let house = Rooms::default();
        assert!(controller.boards(vec![MAC.into()]).contains(&Output::Online(true)));
        controller.link(MAC, true, 1_000);
        let mut say = |kind, payload: Vec<u8>| controller.message(MAC, kind, &payload, 1_000, &house);
        say(DEVICE_INFO_ANSWER, Writer::default().text(2, "salon").text(13, "Salon").text(6, "esp32dev").done());
        say(15, entity(1, "Bandeau").number(12, 35_u32).done());
        say(17, entity(2, "Prise").done());
        say(17, entity(9, "Redémarrer").number(8, 1_u32).done());
        say(16, entity(3, "Température").text(6, "°C").text(9, "temperature").done());
        say(16, entity(4, "Humidité").text(6, "%").text(9, "humidity").done());
        let out = say(LIST_DONE, Vec::new());
        (controller, out)
    }

    #[test]
    fn a_board_becomes_devices() {
        let (mut controller, out) = described();
        let names: Vec<_> = devices(&out).into_iter().map(|device| device.name).collect();
        assert_eq!(names, ["Salon Bandeau", "Salon Prise", "Salon"]);
        assert!(out.contains(&send(MAC, FOLLOW_STATES, Vec::new())));
        let lamp = id("esphome:7c:9e:bd:00:11:22/24-00000001");
        let state = Writer::default().fixed(1, 1).number(2, 1_u32).float(3, 0.4).number(11, 35_u32).float(10, 1.0);
        let state = state.float(4, 1.0).done();
        let out = controller.message(MAC, 24, &state, 2_000, &Rooms::default());
        let expected = [State::Power(true), State::Brightness(Percent::new(40).unwrap()), State::Color(color(0))];
        assert_eq!(out, expected.map(|state| Output::State(lamp.clone(), state)));
        // Une valeur d'une entité rangée dans les réglages ne compte pas.
        let hidden = Writer::default().fixed(1, 9).number(2, 1_u32).done();
        assert!(controller.message(MAC, 26, &hidden, 2_000, &Rooms::default()).is_empty());
    }

    #[test]
    fn a_command_is_sent_and_confirmed() {
        let (mut controller, _) = described();
        let plug = id("esphome:7c:9e:bd:00:11:22/26-00000002");
        let on = Writer::default().fixed(1, 2).number(2, 1_u32).done();
        let sent = vec![Output::Sent(7, State::Power(true)), send(MAC, 33, on.clone())];
        assert_eq!(controller.command(7, &plug, Command::SetPower(true)), sent);
        let known = Output::State(plug.clone(), State::Power(true));
        assert_eq!(controller.message(MAC, 26, &on, 2_000, &Rooms::default()), std::slice::from_ref(&known));
        // L'appareil ne répète pas une valeur qui ne change pas.
        assert_eq!(controller.command(8, &plug, Command::SetPower(true)).last(), Some(&known));
        let out = controller.link(MAC, false, 3_000);
        assert!(out.contains(&Output::Available(plug.clone(), false)));
        assert!(matches!(controller.command(9, &plug, Command::SetPower(true))[..], [Output::Failed(9, _)]));
        let wrong = controller.command(10, &id("esphome:inconnu"), Command::SetPower(true));
        assert!(matches!(wrong[..], [Output::Failed(10, _)]));
    }

    #[test]
    fn a_restart_keeps_what_is_known() {
        let (controller, _) = described();
        let saved = controller.saved(usize::MAX);
        let mut again = Controller::new(&saved);
        let out = again.boards(vec![MAC.into()]);
        assert_eq!(devices(&out).len(), 3);
        assert!(out.iter().any(|output| matches!(output, Output::Available(_, false))));
        assert_eq!(again.saved(usize::MAX), saved);
        // Sans place, les choix restent et l'appareil se décrira de nouveau.
        assert!(controller.saved(10).len() < saved.len());
        // Un appareil retiré est oublié.
        assert!(devices(&again.boards(Vec::new())).is_empty());
        assert!(Controller::new(b"abime").boards(vec![MAC.into()]).contains(&Output::Online(true)));
    }

    /// Un écran relié, qui suit une lampe et la commande.
    fn screen(house: &Rooms) -> Controller {
        let mut controller = Controller::default();
        controller.boards(vec![SCREEN.into()]);
        controller.link(SCREEN, true, 0);
        controller.message(SCREEN, LIST_DONE, &[], 0, house);
        for attribute in ["", "rgb_color"] {
            let wanted = Writer::default().text(1, "light.salon").text(2, attribute).done();
            controller.message(SCREEN, IMPORT, &wanted, 0, house);
        }
        controller
    }

    fn link(name: &str, device: Option<&DeviceId>) -> Request {
        Request::Link { address: SCREEN.into(), name: name.into(), device: device.cloned() }
    }

    #[test]
    fn a_screen_only_reaches_what_was_chosen() {
        let mut house = Rooms::default();
        let lamp = id("zigbee:lampe");
        house.put(&lamp, State::Power(false));
        let mut controller = screen(&house);
        // Rien n'est choisi : l'action est refusée, et son nom retenu.
        let out = controller.message(SCREEN, ACTION, &call("switch.toggle", "switch.bureau", 5), 0, &house);
        assert!(!out.iter().any(|output| matches!(output, Output::Command(..))));
        assert!(out.iter().any(|output| matches!(output, Output::Send { kind: ACTION_ANSWER, .. })));
        let names: Vec<_> = controller.network().nodes[0].calls.iter().map(|call| call.name.clone()).collect();
        assert_eq!(names, ["light.salon", "switch.bureau"]);

        let refused = |out: Vec<Output>, error| assert_eq!(out, [Output::Answer(1, Err(error))]);
        refused(
            controller.request(1, link("light.salon", Some(&id("zigbee:autre"))), &house),
            RequestError::UnknownDevice,
        );
        refused(controller.request(1, link("light.autre", Some(&lamp)), &house), RequestError::InvalidName);

        let out = controller.request(2, link("light.salon", Some(&lamp)), &house);
        assert!(out.contains(&imported(SCREEN, "light.salon", "", "off")), "{out:?}");
        let out = controller.message(SCREEN, ACTION, &call("light.toggle", "light.salon", 0), 0, &house);
        assert_eq!(out, [Output::Command(lamp.clone(), Command::SetPower(true))]);
        // Une porte ne s'ouvre jamais depuis un écran.
        let out = controller.message(SCREEN, ACTION, &call("lock.unlock", "light.salon", 0), 0, &house);
        assert!(matches!(out[..], [Output::Warning(_)]));
    }

    #[test]
    fn a_screen_follows_the_house() {
        let mut house = Rooms::default();
        let lamp = id("zigbee:lampe");
        house.put(&lamp, State::Power(true));
        let mut controller = screen(&house);
        controller.request(1, link("light.salon", Some(&lamp)), &house);
        assert!(controller.changed(&lamp, &house).is_empty(), "rien n'a changé");
        house.put(&lamp, State::Color(color(240)));
        assert_eq!(controller.changed(&lamp, &house), [imported(SCREEN, "light.salon", "rgb_color", "(0, 0, 255)")]);
        assert!(controller.changed(&id("zigbee:autre"), &house).is_empty());
        let out = controller.request(2, link("light.salon", None), &house);
        assert!(out.contains(&imported(SCREEN, "light.salon", "", "unavailable")));
        // Un écran éteint ne reçoit rien, et reçoit tout en revenant.
        controller.request(3, link("light.salon", Some(&lamp)), &house);
        controller.link(SCREEN, false, 0);
        house.put(&lamp, State::Power(false));
        assert!(controller.changed(&lamp, &house).is_empty());
    }

    #[test]
    fn a_hostile_board_stays_bounded() {
        let mut controller = screen(&Rooms::default());
        for at in 0..1_000 {
            let house = Rooms::default();
            controller.message(SCREEN, ACTION, &call("light.toggle", &format!("light.a{at}"), 0), 0, &house);
            controller.message(SCREEN, 17, &entity(at, "Prise").done(), 0, &house);
            controller.message(SCREEN, at % 200, &[0xff; 9], 0, &house);
        }
        controller.link(SCREEN, true, 0);
        for at in 0..1_000 {
            controller.message(SCREEN, 17, &entity(at, "Prise").done(), 0, &Rooms::default());
        }
        controller.message(SCREEN, LIST_DONE, &[], 0, &Rooms::default());
        let node = controller.network().nodes.remove(0);
        assert_eq!((node.calls.len(), node.devices.len()), (MAX_CALLS, MAX_ENTITIES));
    }
}
