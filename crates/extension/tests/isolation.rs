//! Une extension utile fait son travail, une mauvaise ne touche qu'elle-même.
#![allow(clippy::unwrap_used)]

mod support;

use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use genkano_extension::{
    Card, CardId, Devices, Exposure, ExposureError, Extension, Failure, Gathered, Grant, Health, HistoryError,
    Hostname, House, INTERFACE, LoadError, Measure, Refusal, Route, Rules, Runtime, SeenDevice, SeenRoom, Settings,
    Setup, TunnelSecret, Unreadable, Used,
};
use genkano_link::Update;
use genkano_model::{Capability, Celsius, Command, DeviceId, DeviceStates, Event, EventKind, Percent, RoomId, State};
use support::{built, guest, replaced};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};

fn id(text: &str) -> DeviceId {
    DeviceId::new(text).unwrap()
}

/// Des automatisations que l'extension d'essai n'a pas le droit d'exécuter.
struct Closed;

impl Rules for Closed {
    fn begin(&self) {}

    fn news(&self) -> Pin<Box<dyn Future<Output = String> + Send>> {
        Box::pin(async { "{}".into() })
    }

    fn heard(&self, _: String) -> Result<(), Unreadable> {
        Ok(())
    }

    fn end(&self) {}
}

/// Une lampe, un capteur, une serrure et un appareil qui reçoit les réponses.
struct SmallHouse {
    sent: mpsc::UnboundedSender<(DeviceId, Command)>,
    refusing: bool,
    memory: Mutex<Vec<u8>>,
    cards: Mutex<Vec<Card>>,
}

impl House for SmallHouse {
    fn devices(&self) -> Vec<SeenDevice> {
        use Capability as C;
        let device = |name: &str, capabilities: &[C]| SeenDevice {
            id: id(name),
            name: if self.refusing { "Refus".into() } else { name.into() },
            room: Some(SeenRoom { id: RoomId::new("salon").unwrap(), name: "Salon".into() }),
            capabilities: capabilities.to_vec(),
        };
        vec![
            device("lamp", &[C::Power, C::Brightness]),
            device("sensor", &[C::Temperature, C::Humidity, C::Occupancy]),
            device("lock", &[C::Lock]),
            device("answer", &[C::Brightness]),
        ]
    }

    fn device(&self, id: &DeviceId) -> Option<(SeenDevice, DeviceStates)> {
        let device = self.devices().into_iter().find(|device| device.id == *id)?;
        let mut states = DeviceStates::default();
        if device.id.as_str() == "sensor" {
            states.set(State::Temperature(Celsius::new(214).unwrap()));
            states.set(State::Occupancy(true));
        } else if device.id.as_str() == "lock" {
            states.set(State::Lock(true));
        }
        Some((device, states))
    }

    fn place(&self) -> Option<(f64, f64)> {
        Some((48.8566, 2.3522))
    }

    fn measures(&self, device: DeviceId, _: Capability, range: Range<i64>, step_s: i64) -> Gathered<Measure> {
        assert_eq!((device.as_str(), step_s), ("sensor", 300));
        let measure = |at_s| Measure { at_s, low: 190, mean: 200, high: 210 };
        Box::pin(async move { Ok(vec![measure(range.start), measure(range.start + 300)]) })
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

    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal> {
        self.sent.send((device, command)).map_err(|_| Refusal::Busy)
    }
}

/// L'extension d'essai, puis la même qui se dit faite pour une autre interface : elle
/// est alors reliée par les noms, et rien ne doit changer.
fn versions() -> [Vec<u8>; 2] {
    let other = format!("@0.{}.0", "9".repeat(INTERFACE.len() - 2));
    [guest(), replaced(&guest(), &format!("@{INTERFACE}.0"), &other)]
}

struct Trial {
    extension: Extension,
    house: Arc<SmallHouse>,
    received: mpsc::UnboundedReceiver<(DeviceId, Command)>,
}

impl Trial {
    async fn start(runtime: &Runtime, refusing: bool) -> Self {
        Self::start_program(runtime, refusing, guest()).await
    }

    async fn start_program(runtime: &Runtime, refusing: bool, program: Vec<u8>) -> Self {
        let program = runtime.load(program).await.unwrap();
        assert_eq!(program.manifest().name(), "Essai");
        // La serrure n'est pas confiée à l'extension.
        let devices = Devices::Only(["lamp", "sensor", "answer"].map(id).into());
        let grant = Grant { permissions: program.manifest().permissions().clone(), devices };
        let (sent, received) = mpsc::unbounded_channel();
        let house = Arc::new(SmallHouse { sent, refusing, memory: Mutex::default(), cards: Mutex::default() });
        let extension = Extension::spawn(
            runtime.clone(),
            program,
            Setup {
                grant,
                broker: None,
                matter: None,
                esphome: None,
                peers: None,
                bluetooth: None,
                account: None,
                rules: Some(Arc::new(Closed)),
                prefix: "essai:".into(),
            },
            house.clone(),
        )
        .unwrap();
        Self { extension, house, received }
    }

    fn press(&self, action: &str) {
        self.notify("lamp", EventKind::ActionTriggered(action.into()));
    }

    fn notify(&self, device: &str, kind: EventKind) {
        self.extension.notify(&Event { at_ms: 0, device: id(device), kind });
    }

    async fn received(&mut self) -> (String, Command) {
        let (device, command) = timeout(Duration::from_secs(20), self.received.recv()).await.unwrap().unwrap();
        (device.into(), command)
    }

    async fn answer(&mut self, action: &str) -> u8 {
        self.press(action);
        loop {
            if let (device, Command::SetBrightness(level)) = self.received().await
                && device == "answer"
            {
                return level.get();
            }
        }
    }

    async fn failure(&self) -> Failure {
        let mut health = self.extension.health();
        let failed = health.wait_for(|health| matches!(health, Health::Waiting { .. }));
        match timeout(Duration::from_secs(20), failed).await.unwrap().unwrap().clone() {
            Health::Waiting { failure, .. } => failure,
            _ => unreachable!(),
        }
    }

    async fn running(&self) {
        let mut health = self.extension.health();
        timeout(Duration::from_secs(20), health.wait_for(|health| *health == Health::Running)).await.unwrap().unwrap();
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn an_extension_sees_and_does_only_what_was_accepted() {
    for program in versions() {
        let mut trial = Trial::start_program(&Runtime::new(None).unwrap(), false, program).await;
        trial.running().await;

        // La température est permise, la présence non : aucun évènement n'arrive.
        trial.notify("sensor", EventKind::StateChanged(State::Occupancy(false)));
        trial.notify("lock", EventKind::StateChanged(State::Lock(false)));
        trial.notify("lock", EventKind::ActionTriggered("count".into()));
        trial.notify("sensor", EventKind::StateChanged(State::Temperature(Celsius::new(185).unwrap())));
        assert_eq!(trial.received().await, ("lamp".into(), Command::SetPower(true)));

        assert_eq!(trial.answer("count").await, 1);
        assert_eq!(trial.answer("count").await, 2);
        assert_eq!(trial.answer("devices").await, 3);
        assert_eq!(trial.answer("capabilities").await, 4);
        assert_eq!(trial.answer("states").await, 1);
        assert_eq!(trial.answer("refusals").await, 5);
        assert_eq!(trial.answer("provide").await, 9);
        assert_eq!(trial.answer("outside").await, 0);
        // 48,8566° est arrondi à 48,9°.
        assert_eq!(trial.answer("place").await, 89);
        assert_eq!(trial.answer("remember").await, 0);
        assert_eq!(trial.answer("remember").await, 1);
        assert_eq!(trial.answer("cards").await, 4);
        let (card, button) = {
            let cards = trial.house.cards.lock().unwrap();
            let named = |id: &str| CardId::try_from(id.to_owned()).unwrap();
            assert!(cards.len() == 1 && cards[0].has_button(&named("ok")) && !cards[0].has_button(&named("ko")));
            (cards[0].id().clone(), named("ok"))
        };
        assert!(trial.extension.tap(card, button));
        assert_eq!(trial.received().await, ("answer".into(), Command::SetBrightness(Percent::new(61).unwrap())));
        trial.press("wake");
        assert_eq!(trial.received().await, ("answer".into(), Command::SetBrightness(Percent::new(42).unwrap())));
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_quiet_extension_answers_at_once() {
    let mut trial = Trial::start(&Runtime::new(None).unwrap(), false).await;
    trial.running().await;
    let mut delays = Vec::new();
    for _ in 0..21 {
        // La maison est calme entre deux évènements.
        sleep(Duration::from_millis(20)).await;
        let sent = Instant::now();
        trial.answer("count").await;
        delays.push(sent.elapsed());
    }
    delays.sort();
    // Une pause du moteur dure 10 ms.
    assert!(delays[10] < Duration::from_millis(8), "délai médian : {:?}", delays[10]);
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_bad_extension_falls_alone_and_returns() {
    let runtime = Runtime::new(None).unwrap();
    let mut good = Trial::start(&runtime, false).await;
    good.running().await;
    let try_action = async |action: &str| {
        let mut bad = Trial::start(&runtime, false).await;
        bad.running().await;
        assert_eq!(bad.answer("cards").await, 4);
        bad.press(action);
        let failure = bad.failure().await;
        assert!(bad.house.cards.lock().unwrap().is_empty());
        bad.running().await;
        // Elle repart de zéro.
        assert_eq!(bad.answer("count").await, 1);
        failure
    };
    let all = async {
        tokio::join!(
            try_action("loop"),
            try_action("sleep"),
            try_action("panic"),
            try_action("memory"),
            try_action("recurse")
        )
    };
    tokio::pin!(all);
    // Pendant ce temps, l'autre extension répond toujours vite, sur un seul fil.
    let mut slowest = Duration::ZERO;
    let mut asked = 0;
    let failures = loop {
        tokio::select! {
            failures = &mut all => break failures,
            () = tokio::time::sleep(Duration::from_millis(100)) => {
                let since = Instant::now();
                asked += 1;
                if asked < 50 {
                    assert_eq!(good.answer("devices").await, 3);
                    slowest = slowest.max(since.elapsed());
                }
            }
        }
    };
    assert_eq!(failures.0, Failure::TooSlow);
    assert_eq!(failures.1, Failure::TooSlow);
    for crash in [failures.2, failures.3, failures.4] {
        assert!(matches!(crash, Failure::Crashed(_)), "{crash:?}");
    }
    assert!(slowest < Duration::from_millis(250), "{slowest:?}");
    println!("réponse la plus lente à côté des mauvaises : {slowest:?}");
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn commands_are_counted_and_a_refused_start_is_explained() {
    let runtime = Runtime::new(None).unwrap();
    let mut trial = Trial::start(&runtime, false).await;
    trial.running().await;
    // La réponse elle-même est la commande de trop : l'extension tombe.
    trial.press("flood");
    assert!(matches!(trial.failure().await, Failure::Crashed(_)));
    let mut sent = 0;
    while trial.received.try_recv().is_ok() {
        sent += 1;
    }
    assert_eq!(sent, 60);

    let refused = Trial::start(&runtime, true).await;
    assert_eq!(refused.failure().await, Failure::NotStarted("il manque un réglage".into()));
}

/// Un petit serveur web. Rend son port et la dernière demande reçue.
async fn web() -> (u16, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let last = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&last);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut asked = String::new();
                while !asked.ends_with("bonjour") {
                    let mut part = [0; 4096];
                    let read = stream.read(&mut part).await.unwrap();
                    asked.push_str(std::str::from_utf8(&part[..read]).unwrap());
                }
                let path = asked.split(' ').nth(1).unwrap().to_owned();
                *seen.lock().unwrap() = asked;
                let response = match path.as_str() {
                    "/hello" => "HTTP/1.1 200 OK\r\nX-Trial: oui\r\ncontent-length: 4\r\n\r\noui!".to_owned(),
                    "/moved" => {
                        "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/\r\ncontent-length: 0\r\n\r\n".to_owned()
                    }
                    "/huge" => format!("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n{}", "a".repeat(2 * 1024 * 1024)),
                    "/slow" => std::future::pending().await,
                    _ => return,
                };
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    (port, last)
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn an_extension_reaches_only_accepted_servers() {
    for program in versions() {
        let (port, last) = web().await;
        let program = replaced(&program, "55555", &format!("{port:05}"));
        let mut trial = Trial::start_program(&Runtime::new(None).unwrap(), false, program).await;
        trial.running().await;
        assert_eq!(trial.answer("/hello").await, 4);
        let asked = last.lock().unwrap().clone();
        assert!(asked.starts_with("POST /hello") && asked.contains("x-asked: oui"), "{asked}");
        // Une redirection n'est pas suivie : elle mènerait ailleurs.
        assert_eq!(trial.answer("/moved").await, 30);
        assert_eq!(trial.answer("/huge").await, 93);
        assert_eq!(trial.answer("/closed").await, 91);
        assert_eq!(trial.answer("elsewhere").await, 3);
        assert_eq!(trial.answer("many").await, 4);
        assert_eq!(trial.answer("many").await, 0);
    }
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn an_extension_for_another_version_works_without_what_it_ignores() {
    let other = built("crates/extension/tests/other", "other");
    let mut trial = Trial::start_program(&Runtime::new(None).unwrap(), false, other).await;
    trial.running().await;
    // Elle ne connaît pas la présence : l'évènement ne lui parvient pas.
    trial.notify("sensor", EventKind::StateChanged(State::Occupancy(false)));
    trial.notify("sensor", EventKind::StateChanged(State::Temperature(Celsius::new(185).unwrap())));
    assert_eq!(trial.received().await, ("answer".into(), Command::SetBrightness(Percent::new(18).unwrap())));
    assert_eq!(trial.answer("devices").await, 3);
    // La luminosité de deux lampes et la température.
    assert_eq!(trial.answer("capabilities").await, 3);
    assert_eq!(trial.answer("states").await, 1);
    assert_eq!(trial.answer("refusals").await, 1);
    // Ce que Genkano ne connaît pas l'arrête, avec la raison.
    trial.press("teleport");
    let Failure::Crashed(reason) = trial.failure().await else { unreachable!() };
    assert!(reason.contains("ne connaît pas"), "{reason}");

    let older = replaced(&guest(), &format!("@{INTERFACE}.0"), "@0.10.0");
    let refused = Runtime::new(None).unwrap().load(older).await;
    assert!(matches!(refused, Err(LoadError::Incompatible(_))));
}

#[tokio::test]
async fn other_programs_are_refused() {
    let runtime = Runtime::new(None).unwrap();
    for program in [b"ceci n'est pas une extension".to_vec(), b"\0asm\x01\0\0\0".to_vec()] {
        assert!(matches!(runtime.load(program).await, Err(LoadError::Manifest(_))));
    }
    // Un composant vide n'a pas de fiche.
    assert!(matches!(runtime.load(b"\0asm\x0d\0\x01\0".to_vec()).await, Err(LoadError::Manifest(_))));
    assert!(matches!(runtime.load(vec![0; 17 * 1024 * 1024]).await, Err(LoadError::TooBig)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_tunnel_is_checked_before_it_is_held() {
    for program in versions() {
        let trial = Trial::start_program(&Runtime::new(None).unwrap(), false, program).await;
        let (account, tunnel) = ("0123456789abcdef.0123456789abcdef", "6ff42ae2-765d-4adf-8112-31c55c1551ef");
        let expose = async |token: &str| {
            let hostname = Hostname::try_from(account.to_owned()).unwrap();
            let secret = TunnelSecret::known(tunnel.to_owned());
            trial.extension.exposer().unwrap().expose(Exposure { hostname, token: token.to_owned(), secret }).await
        };
        let route = Route { account: account.replace('.', ""), tunnel: tunnel.to_owned() };
        assert_eq!(expose("bon").await, Ok(route));
        assert_eq!(expose("refus").await, Err(ExposureError::NameTaken));
        assert_eq!(expose("faux").await, Err(ExposureError::Refused));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_screen_is_checked_before_it_is_shown() {
    for program in versions() {
        let trial = Trial::start_program(&Runtime::new(None).unwrap(), false, program).await;
        let screen = CardId::try_from("trial".to_owned()).unwrap();
        let visit = async |written: &[(&str, &str)]| {
            let settings: Vec<_> = written.iter().map(|&(name, value)| (name.into(), value.into())).collect();
            let settings = Settings::try_from(settings).unwrap();
            trial.extension.visitor().visit(&screen, settings, "UTC".into(), 0).await
        };
        let page = serde_json::to_value(visit(&[("span", "week")]).await.unwrap()).unwrap();
        assert_eq!(page["sections"][0]["contents"][0]["value"], "6 2 UTC");
        assert_eq!(page["settings"]["span"], "week");
        // Un écran refusé est annoncé tout de suite, sans attendre le délai.
        let start = Instant::now();
        assert!(visit(&[("wrong", "")]).await.is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(visit(&[]).await.is_some());
    }
}
