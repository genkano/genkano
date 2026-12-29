//! Une extension utile fait son travail, une mauvaise ne touche qu'elle-même.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command as Process;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rusty_home_extension::{
    Devices, Extension, Failure, Grant, Health, House, LoadError, Manifest, Refusal, Runtime, SeenDevice,
};
use rusty_home_model::{Capability, Celsius, Command, DeviceId, DeviceStates, Event, EventKind, Percent, State};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};

/// Compile l'extension d'essai une fois.
fn guest() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    let build = || {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/guest");
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("guest");
        let done = Process::new(env!("CARGO"))
            .args(["build", "--release", "--locked", "--quiet", "--target", "wasm32-wasip2", "--target-dir"])
            .arg(&target)
            .current_dir(source)
            .status()
            .unwrap();
        assert!(done.success(), "installe la cible : rustup target add wasm32-wasip2");
        std::fs::read(target.join("wasm32-wasip2/release/guest.wasm")).unwrap()
    };
    BUILT.get_or_init(build).clone()
}

fn id(text: &str) -> DeviceId {
    DeviceId::new(text).unwrap()
}

/// Une lampe, un capteur, une serrure et un appareil qui reçoit les réponses.
struct SmallHouse {
    sent: mpsc::UnboundedSender<(DeviceId, Command)>,
    refusing: bool,
}

impl House for SmallHouse {
    fn devices(&self) -> Vec<SeenDevice> {
        use Capability as C;
        let device = |name: &str, capabilities: &[C]| SeenDevice {
            id: id(name),
            name: if self.refusing { "Refus".into() } else { name.into() },
            room: Some("Salon".into()),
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

    fn send(&self, device: DeviceId, command: Command) -> Result<(), Refusal> {
        self.sent.send((device, command)).map_err(|_| Refusal::Busy)
    }
}

struct Trial {
    extension: Extension,
    received: mpsc::UnboundedReceiver<(DeviceId, Command)>,
}

impl Trial {
    async fn start(runtime: &Runtime, refusing: bool) -> Self {
        let written = r#"{"id":"essai","name":"Essai","version":"0.1.0",
            "permissions":{"read":["temperature"],"control":["power","brightness","lock"]}}"#;
        let manifest: Manifest = serde_json::from_str(written).unwrap();
        // La serrure n'est pas confiée à l'extension.
        let devices = Devices::Only(["lamp", "sensor", "answer"].map(id).into());
        let grant = Grant { permissions: manifest.permissions().clone(), devices };
        let (sent, received) = mpsc::unbounded_channel();
        let house = Arc::new(SmallHouse { sent, refusing });
        let program = runtime.load(guest()).await.unwrap();
        let extension = Extension::spawn(runtime.clone(), &manifest, program, grant, house).unwrap();
        Self { extension, received }
    }

    fn press(&self, action: &str) {
        self.notify("lamp", EventKind::ActionTriggered(action.into()));
    }

    fn notify(&self, device: &str, kind: EventKind) {
        self.extension.notify(Event { at_ms: 0, device: id(device), kind });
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
    let mut trial = Trial::start(&Runtime::new().unwrap(), false).await;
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
    assert_eq!(trial.answer("outside").await, 0);
    trial.press("wake");
    assert_eq!(trial.received().await, ("answer".into(), Command::SetBrightness(Percent::new(42).unwrap())));
}

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn a_bad_extension_falls_alone_and_returns() {
    let runtime = Runtime::new().unwrap();
    let mut good = Trial::start(&runtime, false).await;
    good.running().await;
    let try_action = async |action: &str| {
        let mut bad = Trial::start(&runtime, false).await;
        bad.running().await;
        bad.press(action);
        let failure = bad.failure().await;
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
    let runtime = Runtime::new().unwrap();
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

#[tokio::test]
async fn other_programs_are_refused() {
    let runtime = Runtime::new().unwrap();
    for program in [b"ceci n'est pas une extension".to_vec(), b"\0asm\x01\0\0\0".to_vec()] {
        assert!(matches!(runtime.load(program).await, Err(LoadError::Incompatible(_))));
    }
    // Un composant vide n'a pas les fonctions attendues.
    assert!(matches!(runtime.load(b"\0asm\x0d\0\x01\0".to_vec()).await, Err(LoadError::Incompatible(_))));
    assert!(matches!(runtime.load(vec![0; 17 * 1024 * 1024]).await, Err(LoadError::TooBig)));
}
