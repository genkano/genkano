//! Comportement de la maison simulée.
// Les fonctions utilitaires du fichier ne sont pas reconnues comme des tests.
#![allow(clippy::unwrap_used)]

use rusty_home_model::{
    Capability, Celsius, Command, CommandStatus, DeviceId, EventKind, HeatingMode, Percent, State, Watts,
};
use rusty_home_sim::{CommandError, SimulatedHome};

fn simulation(seed: u64) -> SimulatedHome {
    SimulatedHome::new(seed, 0).unwrap()
}

fn id(id: &str) -> DeviceId {
    DeviceId::new(id).unwrap()
}

#[test]
fn the_home_has_at_least_500_entities_all_with_a_state() {
    let simulation = simulation(1);
    assert_eq!(simulation.home().rooms().count(), 20);
    assert_eq!(simulation.entity_count(), 569);
    for device in simulation.home().devices() {
        for &capability in &device.capabilities {
            assert_eq!(simulation.state(&device.id, capability).unwrap().capability(), capability);
        }
    }
}

#[test]
fn a_command_changes_the_state_and_is_confirmed() {
    let mut simulation = simulation(1);
    let cover = id("salon.volet-gauche");
    let before = simulation.state(&cover, Capability::CoverPosition).unwrap();
    let target = if before == State::CoverPosition(Percent::MIN) { Percent::MAX } else { Percent::MIN };
    let events = simulation.execute(&cover, Command::SetCoverPosition(target)).unwrap();
    assert_eq!(simulation.state(&cover, Capability::CoverPosition), Some(State::CoverPosition(target)));
    assert_eq!(events.len(), 4);
    assert_eq!(events[2].kind, EventKind::StateChanged(State::CoverPosition(target)));
    assert!(matches!(events[3].kind, EventKind::CommandUpdated { status: CommandStatus::Confirmed, .. }));
}

#[test]
fn a_silent_device_makes_the_command_fail() {
    let mut simulation = simulation(1);
    let lock = id("entree.serrure");
    assert!(simulation.set_available(&lock, false).is_some());
    assert!(simulation.set_available(&lock, false).is_none());
    let events = simulation.execute(&lock, Command::SetLock(false)).unwrap();
    assert!(matches!(
        events.last().unwrap().kind,
        EventKind::CommandUpdated { status: CommandStatus::Failed { .. }, .. }
    ));
    assert_eq!(simulation.state(&lock, Capability::Lock), Some(State::Lock(true)));
}

#[test]
fn impossible_commands_are_refused() {
    let mut simulation = simulation(1);
    let sensor = simulation.execute(&id("salon.climat"), Command::SetPower(true));
    assert!(matches!(sensor, Err(CommandError::Unsupported(_))));
    let unknown = simulation.execute(&id("cave.lampe"), Command::SetPower(true));
    assert!(matches!(unknown, Err(CommandError::UnknownDevice(_))));
}

#[test]
fn the_same_seed_gives_the_same_events() {
    let events = |seed| {
        let mut simulation = simulation(seed);
        (0..1000).flat_map(|_| simulation.tick(250)).collect::<Vec<_>>()
    };
    assert!(events(1).len() > 500);
    assert_eq!(events(1), events(1));
    assert_ne!(events(1), events(2));
}

#[test]
fn the_interface_demo_is_up_to_date() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/lib/demo/home.json");
    let demo: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let command = "cargo run -p rusty-home-sim -- home > ui/src/lib/demo/home.json";
    assert!(demo == simulation(1).snapshot(), "démo périmée, relancer : {command}");
}

#[test]
fn a_plug_switched_off_uses_nothing() {
    let mut home = simulation(1);
    let plug = DeviceId::new("salon.prise").unwrap();
    let watts = |home: &SimulatedHome| home.state(&plug, Capability::Consumption);
    home.execute(&plug, Command::SetPower(true)).unwrap();
    for _ in 0..5000 {
        let _ = home.tick(250);
    }
    assert!(matches!(watts(&home), Some(State::Consumption(value)) if value > Watts::MIN));
    home.execute(&plug, Command::SetPower(false)).unwrap();
    assert_eq!(watts(&home), Some(State::Consumption(Watts::MIN)));
    for _ in 0..5000 {
        let _ = home.tick(250);
    }
    assert_eq!(watts(&home), Some(State::Consumption(Watts::MIN)));
}

#[test]
fn brightness_switches_the_lamp() {
    let mut home = simulation(1);
    let lamp = DeviceId::new("salon.plafonnier").unwrap();
    let level = Percent::new(40).unwrap();
    home.execute(&lamp, Command::SetPower(false)).unwrap();
    home.execute(&lamp, Command::SetBrightness(level)).unwrap();
    assert_eq!(home.state(&lamp, Capability::Power), Some(State::Power(true)));
    home.execute(&lamp, Command::SetBrightness(Percent::MIN)).unwrap();
    assert_eq!(home.state(&lamp, Capability::Power), Some(State::Power(false)));
    assert_eq!(home.state(&lamp, Capability::Brightness), Some(State::Brightness(level)));
}

#[test]
fn a_stopped_radiator_does_not_heat() {
    let mut home = simulation(1);
    let radiator = id("salon.radiateur");
    let set = |tenths| Command::SetTargetTemperature(Celsius::new(tenths).unwrap());
    home.execute(&radiator, set(300)).unwrap();
    assert_eq!(home.state(&radiator, Capability::Heating), Some(State::Heating(true)));
    home.execute(&radiator, Command::SetHeatingMode(HeatingMode::Off)).unwrap();
    assert_eq!(home.state(&radiator, Capability::Heating), Some(State::Heating(false)));
}

#[test]
fn someone_uses_the_remote() {
    let mut home = simulation(1);
    let pressed = (0..1000).flat_map(|_| home.tick(500)).any(|event| {
        event.device.as_str() == "salon.telecommande" && matches!(event.kind, EventKind::ActionTriggered(_))
    });
    assert!(pressed);
}
