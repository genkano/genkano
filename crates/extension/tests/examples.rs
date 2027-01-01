//! Les extensions du dossier `extensions` font leur travail dans le vrai moteur.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use genkano_extension::{
    Card, CardId, Devices, Extension, Gathered, Grant, Health, HistoryError, House, Measure, Program, Refusal, Runtime,
    SeenDevice, SeenRoom, Setup, Used,
};
use genkano_link::Update;
use genkano_model::{Capability, Celsius, Command, DeviceId, DeviceStates, Event, EventKind, Percent, RoomId, State};
use support::{built, replaced};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::{advance, pause, resume, sleep, timeout};

type Sent = mpsc::UnboundedReceiver<(DeviceId, Command)>;

/// Une maison dont chaque appareil est rangé sous l'identifiant de sa pièce.
struct Rooms {
    states: Mutex<BTreeMap<(&'static str, DeviceId), DeviceStates>>,
    memory: Mutex<Vec<u8>>,
    cards: Mutex<Vec<Card>>,
    orders: mpsc::UnboundedSender<(DeviceId, Command)>,
}

impl Rooms {
    fn new(devices: &[(&'static str, &str, State)]) -> (Arc<Self>, Sent) {
        let (orders, sent) = mpsc::unbounded_channel();
        let states = devices.iter().map(|&(room, device, state)| {
            let mut states = DeviceStates::default();
            states.set(state);
            ((room, DeviceId::new(device).unwrap()), states)
        });
        (
            Arc::new(Self {
                states: Mutex::new(states.collect()),
                memory: Mutex::default(),
                cards: Mutex::default(),
                orders,
            }),
            sent,
        )
    }

    /// Les cartes montrées, telles que l'interface les reçoit.
    fn shown(&self) -> String {
        serde_json::to_string(&*self.cards.lock().unwrap()).unwrap()
    }

    fn all(&self) -> Vec<(SeenDevice, DeviceStates)> {
        let seen = |(&(room, ref id), states): (&(&'static str, DeviceId), &DeviceStates)| {
            // Toutes les pièces ont le même nom.
            let room = SeenRoom { id: RoomId::new(room).unwrap(), name: "Chambre".into() };
            let capabilities = states.iter().map(|state| state.capability()).collect();
            (SeenDevice { id: id.clone(), name: id.to_string(), room: Some(room), capabilities }, states.clone())
        };
        self.states.lock().unwrap().iter().map(seen).collect()
    }

    /// Un appareil annonce une valeur.
    fn change(&self, extension: &Extension, device: &str, state: State) {
        let device = DeviceId::new(device).unwrap();
        for ((_, id), states) in self.states.lock().unwrap().iter_mut() {
            if *id == device {
                states.set(state);
            }
        }
        extension.notify(&Event { at_ms: 0, device, kind: EventKind::StateChanged(state) });
    }
}

impl House for Rooms {
    fn devices(&self) -> Vec<SeenDevice> {
        self.all().into_iter().map(|(device, _)| device).collect()
    }

    fn device(&self, id: &DeviceId) -> Option<(SeenDevice, DeviceStates)> {
        self.all().into_iter().find(|(device, _)| device.id == *id)
    }

    fn place(&self) -> Option<(f64, f64)> {
        Some((48.8566, 2.3522))
    }

    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal> {
        self.orders.send((device, command)).map_err(|_| Refusal::Busy)
    }

    fn measures(&self, _: DeviceId, _: Capability, _: Range<i64>, _: i64) -> Gathered<Measure> {
        Box::pin(async { Err(HistoryError) })
    }

    fn energy(&self, _: Vec<i64>) -> Gathered<Used> {
        Box::pin(async { Err(HistoryError) })
    }

    fn show(&self, cards: Vec<Card>) {
        *self.cards.lock().unwrap() = cards;
    }

    fn update(&self, _: Update) {}

    fn saved(&self) -> Vec<u8> {
        self.memory.lock().unwrap().clone()
    }

    fn save(&self, data: Vec<u8>) {
        *self.memory.lock().unwrap() = data;
    }
}

async fn start(runtime: &Runtime, program: &Program, house: &Arc<Rooms>) -> Extension {
    let grant = Grant { permissions: program.manifest().permissions().clone(), devices: Devices::All };
    let house: Arc<dyn House> = Arc::<Rooms>::clone(house);
    let setup = Setup {
        grant,
        broker: None,
        matter: None,
        esphome: None,
        peers: None,
        bluetooth: None,
        account: None,
        rules: None,
        prefix: String::new(),
    };
    let extension = Extension::spawn(runtime.clone(), program.clone(), setup, house).unwrap();
    extension.health().wait_for(|health| *health == Health::Running).await.unwrap();
    extension
}

fn target(tenths: i16) -> Celsius {
    Celsius::new(tenths).unwrap()
}

async fn ordered(sent: &mut Sent, device: &str, command: Command) {
    let (to, order) = timeout(Duration::from_secs(90), sent.recv()).await.unwrap().unwrap();
    assert_eq!((to.as_str(), order), (device, command));
}

/// Le temps avance seul dès que plus rien ne travaille.
#[tokio::test(start_paused = true)]
#[ignore = "demande la cible wasm32-wasip2"]
async fn an_open_window_lowers_only_its_room() {
    let runtime = Runtime::new(None).unwrap();
    let program = runtime.load(built("extensions/window-heating", "window_heating")).await.unwrap();
    let (house, mut sent) = Rooms::new(&[
        ("nord", "fenetre", State::Contact(false)),
        ("nord", "radiateur", State::TargetTemperature(target(205))),
        ("sud", "autre-fenetre", State::Contact(false)),
        ("sud", "autre-radiateur", State::TargetTemperature(target(190))),
    ]);
    let extension = start(&runtime, &program, &house).await;
    house.change(&extension, "fenetre", State::Contact(true));
    // Une fenêtre qui bat ailleurs ne retarde rien, et ne baisse rien.
    for open in [true, false, true, false, true, false] {
        sleep(Duration::from_secs(20)).await;
        house.change(&extension, "autre-fenetre", State::Contact(open));
    }
    ordered(&mut sent, "radiateur", Command::SetTargetTemperature(target(70))).await;
    house.change(&extension, "radiateur", State::TargetTemperature(target(70)));
    assert!(timeout(Duration::from_secs(600), sent.recv()).await.is_err());

    assert!(house.shown().contains(r#""label":"Chambre","value":"Baissé, 20,5 °C ensuite""#), "{}", house.shown());

    // La température d'avant survit à un redémarrage.
    drop(extension);
    let extension = start(&runtime, &program, &house).await;
    house.change(&extension, "fenetre", State::Contact(false));
    ordered(&mut sent, "radiateur", Command::SetTargetTemperature(target(205))).await;
    house.change(&extension, "radiateur", State::TargetTemperature(target(205)));
    assert!(timeout(Duration::from_secs(600), sent.recv()).await.is_err());
    assert_eq!(house.saved(), b"{}");
    assert!(house.shown().contains("Rien à signaler"), "{}", house.shown());
}

/// Annonce toujours une forte chaleur, et transmet chaque adresse demandée.
async fn weather() -> (u16, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (asked, requests) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            let body = r#"{"current":{"time":"2027-07-14T11:30","temperature_2m":26.4,"is_day":1},
                "daily":{"time":["2027-07-14"],"temperature_2m_max":[33.1]}}"#;
            let length = body.len();
            let answer = format!("HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {length}\r\n\r\n{body}");
            stream.write_all(answer.as_bytes()).await.unwrap();
            asked.send(String::from_utf8(request).unwrap()).unwrap();
        }
    });
    (port, requests)
}

/// Passe un moment d'un coup, sans presser la vraie demande réseau qui suit.
async fn skip(seconds: u64) {
    pause();
    advance(Duration::from_secs(seconds)).await;
    resume();
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_hot_day_closes_the_covers_once() {
    let (port, mut requests) = weather().await;
    let server = format!("http://127.0.0.1:{port:05}");
    let program = built("extensions/heat-shield", "heat_shield");
    let program = replaced(&program, "\"https://api.open-meteo.com\"", &format!("\"{server}\"    "));
    let program = replaced(&program, "https://api.open-meteo.com/v1/", &format!("{server}/////v1/"));
    let runtime = Runtime::new(None).unwrap();
    let program = runtime.load(program).await.unwrap();
    let cover = |level| State::CoverPosition(Percent::new(level).unwrap());
    let (house, mut sent) = Rooms::new(&[("nord", "ferme", cover(5)), ("nord", "ouvert", cover(80))]);
    let extension = start(&runtime, &program, &house).await;
    assert!(house.shown().contains("En attente"), "{}", house.shown());

    skip(61).await;
    ordered(&mut sent, "ouvert", Command::SetCoverPosition(Percent::new(10).unwrap())).await;
    let request = requests.recv().await.unwrap();
    assert!(request.contains("latitude=48.9&longitude=2.4&"), "{request}");

    // Une personne l'a laissé ouvert : il ne se referme pas le même jour.
    skip(31 * 60).await;
    timeout(Duration::from_secs(10), requests.recv()).await.unwrap().unwrap();
    assert!(timeout(Duration::from_millis(500), sent.recv()).await.is_err());
    assert!(house.shown().contains("33 °C") && house.shown().contains("Fermés aujourd'hui"), "{}", house.shown());

    // Le bouton de sa carte ferme tout de suite.
    let named = |id: &str| CardId::try_from(id.to_owned()).unwrap();
    assert!(house.cards.lock().unwrap()[0].has_button(&named("close")));
    assert!(extension.tap(named("covers"), named("close")));
    ordered(&mut sent, "ouvert", Command::SetCoverPosition(Percent::new(10).unwrap())).await;
}
