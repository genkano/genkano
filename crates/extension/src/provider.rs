//! Les appareils apportés par une extension. L'hôte les vérifie et suit leurs
//! commandes lui-même : une extension qui tombe n'en laisse aucune sans réponse.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use genkano_link::{Call, Closed, Commands, Health, Network, Node, Request, RequestError, Update};
use genkano_model::{
    Celsius, Command, CommandId, Device, DeviceId, DeviceStates, Event, EventKind, Percent, State, Thermostat,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::House;
use crate::runtime::bindings::genkano::extension::{live, provider, types};
use crate::supervisor::Incoming;

const MAX_DEVICES: usize = 2_000;
const MAX_ACTIONS: usize = 200;
/// Les noms qu'un appareil physique peut appeler.
const MAX_CALLS: usize = 200;
const MAX_TEXT: usize = 200;
/// Le temps laissé à l'extension pour envoyer une commande.
const ORDER_MS: u64 = 10_000;
/// Une extension a ses propres délais, plus courts : ceux-ci couvrent un oubli.
/// Un appareil ajouté avec un code peut prendre trois minutes.
const ANSWER_TIME: Duration = Duration::from_secs(70);
const ADD_TIME: Duration = Duration::from_secs(190);
const STOPPED: &str = "l'extension qui relie cet appareil est arrêtée";

/// Les appareils d'une extension et ce qui attend une réponse.
pub(crate) struct Provider {
    house: Arc<dyn House>,
    /// Ajouté aux identifiants, pour qu'une extension ne prenne pas la place
    /// d'un appareil qui n'est pas à elle.
    prefix: String,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// L'extension tourne. Une commande envoyée plus tôt serait perdue.
    running: bool,
    /// L'extension est arrêtée pour de bon : ses appareils ne sont plus à elle.
    retired: bool,
    network: Network,
    devices: BTreeMap<DeviceId, Device>,
    states: BTreeMap<DeviceId, DeviceStates>,
    available: BTreeMap<DeviceId, bool>,
    /// Les commandes que l'extension n'a pas encore envoyées.
    waiting: BTreeMap<CommandId, (DeviceId, Command, u64)>,
    /// Celles que l'appareil doit confirmer.
    commands: Commands,
    asks: BTreeMap<u64, oneshot::Sender<Result<(), RequestError>>>,
    last_ask: u64,
}

impl Known {
    fn start(&mut self, id: CommandId, device: DeviceId, command: Command, outcome: Result<State, String>) -> Events {
        Events(self.commands.start(id, device, command, outcome, now_ms()))
    }
}

struct Events(Vec<Event>);

impl Provider {
    pub(crate) fn new(house: Arc<dyn House>, prefix: String) -> Self {
        // Partir de l'heure évite de reprendre un numéro utilisé avant un redémarrage.
        let known = Known { last_ask: now_ms(), ..Known::default() };
        Self { house, prefix, known: Mutex::new(known) }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Le verrou de `known` est tenu : l'ordre des annonces est celui des changements.
    fn announce(&self, Events(events): Events) {
        for event in events {
            self.house.update(Update::Event(event));
        }
    }

    fn id(&self, own: &str) -> Option<DeviceId> {
        if own.trim().is_empty() || own.len() > MAX_TEXT {
            return None;
        }
        DeviceId::new(format!("{}{own}", self.prefix)).ok()
    }

    /// L'extension démarre.
    pub(crate) fn begin(&self) {
        self.known().running = true;
    }

    /// L'extension est tombée : rien de ce qui l'attendait n'aura de réponse.
    pub(crate) fn fall(&self) {
        let mut known = self.known();
        known.running = false;
        if known.retired {
            return;
        }
        for (id, (device, command, _)) in std::mem::take(&mut known.waiting) {
            let events = known.start(id, device, command, Err(STOPPED.into()));
            self.announce(events);
        }
        let failed = known.commands.expire(u64::MAX);
        self.announce(Events(failed));
        // Sans expéditeur, chaque demande est déclarée hors ligne.
        known.asks.clear();
        self.house.update(Update::Online(false));
        if known.network.open_until_ms.take().is_some() {
            self.house.update(Update::Network(known.network.clone()));
        }
        let at_ms = now_ms();
        for (device, available) in &mut known.available {
            if std::mem::replace(available, false) {
                let kind = EventKind::AvailabilityChanged(false);
                self.house.update(Update::Event(Event { at_ms, device: device.clone(), kind }));
            }
        }
    }

    /// Arrête tout échange. Un dernier geste de l'extension n'a plus d'effet.
    pub(crate) fn retire(&self) {
        let mut known = self.known();
        *known = Known { retired: true, ..Known::default() };
    }

    /// Une commande attend d'être envoyée ou confirmée. Il faut appeler `tick`.
    pub(crate) fn is_waiting(&self) -> bool {
        let known = self.known();
        !known.waiting.is_empty() || !known.commands.is_empty()
    }

    /// Fait échouer les commandes trop vieilles.
    pub(crate) fn tick(&self) {
        let mut known = self.known();
        let now_ms = now_ms();
        let late: Vec<_> = known.waiting.extract_if(.., |_, (.., deadline_ms)| *deadline_ms <= now_ms).collect();
        for (id, (device, command, _)) in late {
            let events = known.start(id, device, command, Err("l'extension n'a pas envoyé la commande".into()));
            self.announce(events);
        }
        let failed = known.commands.expire(now_ms);
        self.announce(Events(failed));
    }

    pub(crate) fn offer(&self, offered: Vec<provider::Offered>) -> Result<(), provider::Refusal> {
        use provider::Refusal;
        if offered.len() > MAX_DEVICES {
            return Err(Refusal::TooMany);
        }
        let mut devices = BTreeMap::new();
        for device in offered {
            let texts = device.actions.iter().chain([&device.name]);
            if device.actions.len() > MAX_ACTIONS || texts.into_iter().any(|text| text.len() > MAX_TEXT) {
                return Err(Refusal::TooMany);
            }
            let id = self.id(&device.id).ok_or(Refusal::Invalid)?;
            let thermostat = device.thermostat.map(thermostat).transpose()?;
            let device = Device {
                id: id.clone(),
                name: device.name,
                placement: None,
                capabilities: device.capabilities.into_iter().map(Into::into).collect(),
                thermostat,
                actions: device.actions.into_iter().collect(),
            };
            if devices.insert(id, device).is_some() {
                return Err(Refusal::Invalid);
            }
        }
        let mut known = self.known();
        if known.retired {
            return Ok(());
        }
        known.states.retain(|id, _| devices.contains_key(id));
        known.available.retain(|id, _| devices.contains_key(id));
        known.devices = devices;
        self.house.update(Update::Devices(known.devices.values().cloned().collect()));
        Ok(())
    }

    /// Ceux des appareils offerts qui sont des caméras.
    pub(crate) fn show(&self, cameras: &[String]) -> Result<(), live::Refusal> {
        if cameras.len() > MAX_DEVICES {
            return Err(live::Refusal::TooMany);
        }
        let known = self.known();
        if !known.retired {
            let cameras = cameras.iter().filter_map(|own| self.id(own));
            let cameras = cameras.filter(|id| known.devices.contains_key(id)).collect();
            self.house.update(Update::Cameras(cameras));
        }
        Ok(())
    }

    /// Le nom que l'extension donne à l'un de ses appareils.
    pub(crate) fn own(&self, device: &DeviceId) -> Option<String> {
        self.known().devices.get(device)?;
        device.as_str().strip_prefix(&self.prefix).map(str::to_owned)
    }

    pub(crate) fn reachable(&self, online: bool) {
        let known = self.known();
        if !known.retired {
            self.house.update(Update::Online(online));
        }
    }

    pub(crate) fn report(&self, reports: Vec<provider::Report>) {
        let mut known = self.known();
        let at_ms = now_ms();
        for report in reports {
            let (own, kind) = match report {
                provider::Report::State(types::StateChange { device, state }) => {
                    let Ok(state) = State::try_from(state) else { continue };
                    (device, EventKind::StateChanged(state))
                }
                provider::Report::Pressed(types::Press { device, action }) => {
                    (device, EventKind::ActionTriggered(action))
                }
                provider::Report::Available(provider::Availability { device, online }) => {
                    (device, EventKind::AvailabilityChanged(online))
                }
            };
            let Some(device) = self.id(&own) else { continue };
            let Known { devices, states, available, commands, .. } = &mut *known;
            let Some(described) = devices.get(&device) else { continue };
            let mut confirmed = Vec::new();
            let is_news = match &kind {
                EventKind::StateChanged(state) if described.capabilities.contains(&state.capability()) => {
                    confirmed = commands.reported(&device, *state, at_ms);
                    states.entry(device.clone()).or_default().set(*state)
                }
                // Un geste vient du réseau : seuls ceux d'un appareil à boutons comptent.
                EventKind::ActionTriggered(action) => !described.actions.is_empty() && action.len() <= MAX_TEXT,
                EventKind::AvailabilityChanged(online) => available.insert(device.clone(), *online) != Some(*online),
                _ => false,
            };
            if is_news {
                self.house.update(Update::Event(Event { at_ms, device, kind }));
            }
            self.announce(Events(confirmed));
        }
    }

    pub(crate) fn describe(&self, network: provider::Network) -> Result<(), provider::Refusal> {
        use provider::Refusal;
        if network.nodes.len() > MAX_DEVICES {
            return Err(Refusal::TooMany);
        }
        let node = |node: provider::Node| {
            let texts = [&node.address, &node.name].into_iter().chain(&node.product);
            let texts = texts.chain(node.calls.iter().map(|call| &call.name));
            let too_many = node.devices.len() > MAX_ACTIONS || node.calls.len() > MAX_CALLS;
            if too_many || texts.into_iter().any(|text| text.len() > MAX_TEXT) {
                return Err(Refusal::TooMany);
            }
            let devices: Option<_> = node.devices.iter().map(|device| self.id(device)).collect();
            // L'appareil choisi peut venir d'une autre extension : son identifiant est entier.
            let calls = node.calls.into_iter().map(|provider::Call { name, device }| {
                let device = device.map(DeviceId::new).transpose().map_err(|_| Refusal::Invalid)?;
                Ok(Call { name, device })
            });
            let battery = node.health.battery.map(Percent::new).transpose().map_err(|_| Refusal::Invalid)?;
            Ok(Node {
                address: node.address,
                name: node.name,
                product: node.product,
                progress: node.progress.into(),
                devices: devices.ok_or(Refusal::Invalid)?,
                health: Health {
                    silent: node.health.silent,
                    last_heard_ms: node.health.last_heard_ms,
                    battery,
                    weak_battery: node.health.weak_battery,
                    weak_link: node.health.weak_link,
                },
                calls: calls.collect::<Result<_, _>>()?,
            })
        };
        let nodes = network.nodes.into_iter().map(node).collect::<Result<_, _>>()?;
        let provider::Network { open_until_ms, availability, bluetooth, .. } = network;
        let mut known = self.known();
        if !known.retired {
            known.network = Network { open_until_ms, availability, bluetooth, nodes };
            self.house.update(Update::Network(known.network.clone()));
        }
        Ok(())
    }

    pub(crate) fn sent(&self, order: u64, expected: types::State) {
        let mut known = self.known();
        if let Some((device, command, _)) = known.waiting.remove(&CommandId(order)) {
            let expected = State::try_from(expected).map_err(|error| error.to_string());
            let events = known.start(CommandId(order), device, command, expected);
            self.announce(events);
        }
    }

    pub(crate) fn failed(&self, order: u64, reason: &str) {
        let mut known = self.known();
        let id = CommandId(order);
        let events = match known.waiting.remove(&id) {
            Some((device, command, _)) => known.start(id, device, command, Err(reason.into())),
            None => Events(known.commands.fail(id, reason, now_ms())),
        };
        self.announce(events);
    }

    pub(crate) fn answer(&self, ask: u64, result: Result<(), provider::Failure>) {
        if let Some(asker) = self.known().asks.remove(&ask) {
            // Une erreur veut dire que plus personne n'attend.
            let _ = asker.send(result.map_err(Into::into));
        }
    }
}

fn thermostat(limits: provider::Thermostat) -> Result<Thermostat, provider::Refusal> {
    let read = || {
        let step = NonZeroU16::new(limits.step)?;
        let modes: BTreeSet<_> = limits.modes.iter().copied().map(Into::into).collect();
        Thermostat::new(Celsius::new(limits.min).ok()?, Celsius::new(limits.max).ok()?, step, modes).ok()
    };
    read().ok_or(provider::Refusal::Invalid)
}

/// Parle à l'extension qui relie des appareils.
#[derive(Clone)]
pub struct Courier {
    pub(crate) provider: Arc<Provider>,
    pub(crate) events: mpsc::Sender<Incoming>,
}

impl Courier {
    /// Envoie une commande. Son avancement arrive avec les autres changements,
    /// même si elle échoue tout de suite.
    pub async fn send(&self, id: CommandId, device: DeviceId, command: Command) -> Result<(), Closed> {
        let own = device.as_str().strip_prefix(&self.provider.prefix).ok_or(Closed)?.to_owned();
        {
            let mut known = self.provider.known();
            if known.retired {
                return Err(Closed);
            }
            if !known.running {
                let events = known.start(id, device, command, Err(STOPPED.into()));
                self.provider.announce(events);
                return Ok(());
            }
            known.waiting.insert(id, (device, command, now_ms().saturating_add(ORDER_MS)));
        }
        let order = types::Order { id: id.0, device: own, command: command.into() };
        self.events.send(Incoming::Direct(types::Event::Ordered(order))).await.map_err(|_| Closed)
    }

    /// Change le réseau de l'extension et attend sa réponse.
    pub async fn request(&self, request: Request) -> Result<(), RequestError> {
        let (id, answered) = {
            let mut known = self.provider.known();
            if !known.running {
                return Err(RequestError::Offline);
            }
            let (asker, answered) = oneshot::channel();
            known.last_ask += 1;
            let id = known.last_ask;
            known.asks.retain(|_, asker| !asker.is_closed());
            known.asks.insert(id, asker);
            (id, answered)
        };
        let time = if matches!(request, Request::Add(_)) { ADD_TIME } else { ANSWER_TIME };
        let ask = types::Event::Asked(types::Ask { id, wish: request.into() });
        self.events.send(Incoming::Direct(ask)).await.map_err(|_| RequestError::Offline)?;
        match timeout(time, answered).await {
            Ok(answer) => answer.unwrap_or(Err(RequestError::Offline)),
            Err(_) => Err(RequestError::NoAnswer),
        }
    }
}

fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use genkano_model::{Capability, CommandStatus};

    use std::ops::Range;

    use super::*;
    use crate::{Card, Refusal, SeenDevice};
    use crate::{Gathered, HistoryError, Measure, Used};

    /// Garde ce que l'extension annonce.
    #[derive(Default)]
    struct Notebook(Mutex<Vec<Update>>);

    impl Notebook {
        fn read(&self) -> Vec<Update> {
            std::mem::take(&mut self.0.lock().unwrap())
        }

        fn events(&self) -> Vec<(String, EventKind)> {
            let event = |update| match update {
                Update::Event(event) => Some((event.device.into(), event.kind)),
                _ => None,
            };
            self.read().into_iter().filter_map(event).collect()
        }

        /// Où en sont les commandes, dans l'ordre des annonces.
        fn statuses(&self) -> Vec<(u64, &'static str)> {
            let status = |(_, kind)| match kind {
                EventKind::CommandUpdated { id, status } => Some((
                    id.0,
                    match status {
                        CommandStatus::Requested => "demandée",
                        CommandStatus::Sent => "envoyée",
                        CommandStatus::Confirmed => "confirmée",
                        CommandStatus::Failed { .. } => "échouée",
                    },
                )),
                _ => None,
            };
            self.events().into_iter().filter_map(status).collect()
        }
    }

    impl House for Notebook {
        fn devices(&self) -> Vec<SeenDevice> {
            Vec::new()
        }

        fn device(&self, _: &DeviceId) -> Option<(SeenDevice, DeviceStates)> {
            None
        }

        fn place(&self) -> Option<(f64, f64)> {
            None
        }

        fn send(&self, _: DeviceId, _: Command) -> Result<(), Refusal> {
            Err(Refusal::Busy)
        }

        fn measures(&self, _: DeviceId, _: Capability, _: Range<i64>, _: i64) -> Gathered<Measure> {
            Box::pin(async { Err(HistoryError) })
        }

        fn energy(&self, _: Vec<i64>) -> Gathered<Used> {
            Box::pin(async { Err(HistoryError) })
        }

        fn show(&self, _: Vec<Card>) {}

        fn update(&self, update: Update) {
            self.0.lock().unwrap().push(update);
        }

        fn saved(&self) -> Vec<u8> {
            Vec::new()
        }

        fn save(&self, _: Vec<u8>) {}
    }

    fn lamp(id: &str) -> provider::Offered {
        provider::Offered {
            id: id.into(),
            name: "Lampe".into(),
            capabilities: vec![types::Capability::Power],
            thermostat: None,
            actions: Vec::new(),
        }
    }

    fn power(device: &str, on: bool) -> Vec<provider::Report> {
        let state = types::State::Power(on);
        vec![provider::Report::State(types::StateChange { device: device.into(), state })]
    }

    fn trial() -> (Arc<Notebook>, Courier, mpsc::Receiver<Incoming>) {
        let house = Arc::new(Notebook::default());
        let provider = Arc::new(Provider::new(house.clone(), "essai:".into()));
        provider.begin();
        provider.offer(vec![lamp("a"), lamp("b")]).unwrap();
        house.read();
        let (events, received) = mpsc::channel(8);
        (house, Courier { provider, events }, received)
    }

    async fn switch(courier: &Courier, id: u64, device: &str) {
        let device = DeviceId::new(device).unwrap();
        courier.send(CommandId(id), device, Command::SetPower(true)).await.unwrap();
    }

    #[test]
    fn devices_are_named_after_their_extension_and_checked() {
        let (house, courier, _) = trial();
        let provider = &courier.provider;
        provider.offer(vec![lamp("a")]).unwrap();
        let updates = house.read();
        let [Update::Devices(devices)] = &updates[..] else { panic!("{updates:?}") };
        assert_eq!(devices[0].id.as_str(), "essai:a");

        let limits = provider::Thermostat { min: 300, max: 50, step: 5, modes: Vec::new() };
        for wrong in [
            vec![lamp("a"), lamp("a")],
            vec![lamp(" ")],
            vec![lamp(&"a".repeat(MAX_TEXT + 1))],
            vec![provider::Offered { name: "a".repeat(MAX_TEXT + 1), ..lamp("a") }],
            vec![provider::Offered { thermostat: Some(limits), ..lamp("a") }],
            (0..=MAX_DEVICES).map(|id| lamp(&id.to_string())).collect(),
        ] {
            assert!(provider.offer(wrong).is_err());
        }
        assert!(house.read().is_empty());
    }

    #[test]
    fn only_news_of_known_devices_are_told() {
        let (house, courier, _) = trial();
        let provider = &courier.provider;
        provider.report([power("a", true), power("a", true), power("essai:a", true), power("absent", true)].concat());
        let warm = types::StateChange { device: "a".into(), state: types::State::Temperature(210) };
        let press = types::Press { device: "a".into(), action: "simple".into() };
        provider.report(vec![provider::Report::State(warm), provider::Report::Pressed(press)]);
        let expected = ("essai:a".to_owned(), EventKind::StateChanged(State::Power(true)));
        assert_eq!(house.events(), [expected]);
    }

    #[tokio::test]
    async fn a_command_is_followed_until_its_value() {
        let (house, courier, mut received) = trial();
        let provider = &courier.provider;
        switch(&courier, 1, "essai:a").await;
        let Some(Incoming::Direct(types::Event::Ordered(order))) = received.recv().await else { panic!() };
        assert_eq!((order.id, order.device.as_str()), (1, "a"));
        assert!(provider.is_waiting());
        provider.sent(1, types::State::Power(true));
        provider.report(power("b", true));
        assert_eq!(house.statuses(), [(1, "demandée"), (1, "envoyée")]);
        provider.report(power("a", true));
        assert_eq!(house.statuses(), [(1, "confirmée")]);
        assert!(!provider.is_waiting());

        // Une valeur déjà connue confirme aussi.
        switch(&courier, 2, "essai:a").await;
        provider.sent(2, types::State::Power(true));
        provider.report(power("a", true));
        assert_eq!(house.statuses(), [(2, "demandée"), (2, "envoyée"), (2, "confirmée")]);

        // Une commande plus récente remplace celle qui attend.
        switch(&courier, 3, "essai:a").await;
        switch(&courier, 4, "essai:a").await;
        provider.sent(3, types::State::Power(true));
        provider.sent(4, types::State::Power(true));
        provider.failed(4, "refusée");
        // Un numéro inconnu ne change rien.
        provider.sent(9, types::State::Power(true));
        let expected =
            [(3, "demandée"), (3, "envoyée"), (4, "demandée"), (3, "échouée"), (4, "envoyée"), (4, "échouée")];
        assert_eq!(house.statuses(), expected);

        // L'appareil d'une autre extension n'est jamais commandé.
        let other = DeviceId::new("autre:a").unwrap();
        assert!(courier.send(CommandId(5), other, Command::SetPower(true)).await.is_err());
    }

    #[tokio::test]
    async fn a_fallen_extension_leaves_nothing_unanswered() {
        let (house, courier, _received) = trial();
        let provider = &courier.provider;
        let available = |online| provider::Report::Available(provider::Availability { device: "a".into(), online });
        provider.report(vec![available(true)]);
        switch(&courier, 1, "essai:a").await;
        switch(&courier, 2, "essai:b").await;
        provider.sent(2, types::State::Power(true));
        house.read();
        let asking = tokio::spawn({
            let courier = courier.clone();
            async move { courier.request(Request::Open(true)).await }
        });
        while provider.known().asks.is_empty() {
            tokio::task::yield_now().await;
        }
        provider.fall();
        assert_eq!(asking.await.unwrap(), Err(RequestError::Offline));
        let updates = house.read();
        assert!(updates.contains(&Update::Online(false)), "{updates:?}");
        let ended: Vec<_> = updates
            .iter()
            .filter_map(|update| match update {
                Update::Event(Event {
                    kind: EventKind::CommandUpdated { id, status: CommandStatus::Failed { .. } },
                    ..
                }) => Some(id.0),
                _ => None,
            })
            .collect();
        assert_eq!(ended, [1, 2]);
        let gone = |update: &Update| {
            matches!(update, Update::Event(Event { kind: EventKind::AvailabilityChanged(false), .. }))
        };
        assert_eq!(updates.iter().filter(|update| gone(update)).count(), 1);

        // Pendant l'arrêt, une commande échoue tout de suite.
        switch(&courier, 3, "essai:a").await;
        assert_eq!(house.statuses(), [(3, "demandée"), (3, "échouée")]);
        assert_eq!(courier.request(Request::Open(true)).await, Err(RequestError::Offline));

        // Une extension retirée ne dit plus rien.
        provider.retire();
        provider.offer(vec![lamp("a")]).unwrap();
        provider.reachable(true);
        provider.fall();
        assert!(house.read().is_empty());
        let lamp = DeviceId::new("essai:a").unwrap();
        assert!(courier.send(CommandId(4), lamp, Command::SetPower(true)).await.is_err());
    }

    #[test]
    fn a_thermostat_keeps_its_limits() {
        let (house, courier, _) = trial();
        let limits = provider::Thermostat { min: 50, max: 300, step: 5, modes: vec![types::Heating::Heat] };
        let capabilities = vec![types::Capability::TargetTemperature];
        courier
            .provider
            .offer(vec![provider::Offered { thermostat: Some(limits), capabilities, ..lamp("r") }])
            .unwrap();
        let updates = house.read();
        let [Update::Devices(devices)] = &updates[..] else { panic!("{updates:?}") };
        assert!(devices[0].capabilities.contains(&Capability::TargetTemperature));
        assert_eq!(devices[0].thermostat.as_ref().unwrap().range().1, Celsius::new(300).unwrap());
    }
}
