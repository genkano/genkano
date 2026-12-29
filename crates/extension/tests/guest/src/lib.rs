//! Une extension d'essai. Le geste d'un bouton choisit ce qu'elle fait.

use std::cell::Cell;

use rusty_home::extension::home::{devices, send, states};
use rusty_home::extension::host::{Level, log, wake_in};
use rusty_home::extension::types::{Command, State};

wit_bindgen::generate!({ path: "../../wit" });

struct Trial;

thread_local! {
    static PRESSES: Cell<u32> = const { Cell::new(0) };
}

/// Montre un résultat au test : l'hôte voit la luminosité demandée.
fn answer(value: usize) {
    send("answer", Command::SetBrightness(value.min(100) as u8)).unwrap();
}

impl Guest for Trial {
    fn start() -> Result<(), String> {
        log(Level::Info, "prête");
        if devices().iter().any(|device| device.name == "Refus") { Err("il manque un réglage".into()) } else { Ok(()) }
    }

    fn handle(event: Event) {
        match event {
            Event::Timer => answer(42),
            Event::StateChanged(change) => {
                if let State::Temperature(value) = change.state {
                    send("lamp", Command::SetPower(value < 200)).unwrap();
                }
            }
            Event::Pressed(press) => match press.action.as_str() {
                "count" => {
                    PRESSES.set(PRESSES.get() + 1);
                    answer(PRESSES.get() as usize);
                }
                "devices" => answer(devices().len()),
                "capabilities" => answer(devices().iter().map(|device| device.capabilities.len()).sum()),
                "states" => answer(states("sensor").len() + states("lock").len() + states("absent").len()),
                "refusals" => {
                    let refused = [
                        send("lock", Command::SetLock(false)),
                        send("absent", Command::SetPower(true)),
                        send("sensor", Command::SetPower(true)),
                        send("lamp", Command::SetCoverPosition(0)),
                        send("answer", Command::SetBrightness(140)),
                    ];
                    use rusty_home::extension::home::Refusal as R;
                    let expected = [R::UnknownDevice, R::UnknownDevice, R::Unsupported, R::NotAllowed, R::InvalidValue];
                    answer(refused.iter().zip(expected).filter(|(got, wanted)| **got == Err(*wanted)).count());
                }
                "flood" => answer((0..200).filter(|_| send("lamp", Command::SetPower(true)).is_ok()).count()),
                "wake" => wake_in(1),
                "loop" => loop {
                    std::hint::black_box(0);
                },
                "sleep" => std::thread::sleep(std::time::Duration::from_secs(3600)),
                "panic" => panic!("exprès"),
                "recurse" => {
                    std::hint::black_box(recurse(0));
                }
                "memory" => {
                    let mut kept = Vec::new();
                    loop {
                        kept.push(vec![1u8; 1024 * 1024]);
                    }
                }
                "outside" => {
                    let doors = [
                        std::fs::read("/etc/hostname").is_ok(),
                        std::fs::read_dir("/").is_ok_and(|mut files| files.next().is_some()),
                        std::net::TcpStream::connect(("127.0.0.1", 8420)).is_ok(),
                        std::net::UdpSocket::bind(("127.0.0.1", 0)).is_ok(),
                        std::env::vars().next().is_some(),
                    ];
                    answer(doors.into_iter().filter(|open| *open).count());
                }
                _ => {}
            },
        }
    }
}

#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    std::hint::black_box(recurse(depth + 1)) + depth
}

export!(Trial);
