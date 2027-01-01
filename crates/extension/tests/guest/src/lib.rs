//! Une extension d'essai. Le geste d'un bouton choisit ce qu'elle fait.

use std::cell::Cell;

use genkano::extension::automation;
use genkano::extension::cards::{Button, Card, Line, Refusal as Hidden, show};
use genkano::extension::clock::day_start;
use genkano::extension::controls;
use genkano::extension::esphome;
use genkano::extension::history::{self, energy, measures};
use genkano::extension::home::{devices, place, send, states};
use genkano::extension::host::{Level, log, save, saved, wake_in};
use genkano::extension::matter;
use genkano::extension::mqtt;
use genkano::extension::network::{Method, Refusal, Request, fetch};
use genkano::extension::peers;
use genkano::extension::provider;
use genkano::extension::screens::{self, Arrangement, Content, Figure, Page, Section};
use genkano::extension::sockets;
use genkano::extension::tunnel;
use genkano::extension::types::{Capability, Command, Header, PeerLine, RequestFailure, State, Visit};

wit_bindgen::generate!({ path: "../../wit" });

/// Sa fiche, lue par l'hôte sans exécuter le programme.
#[unsafe(link_section = "genkano:manifest")]
#[used]
static MANIFEST: [u8; include_bytes!("../manifest.json").len()] = *include_bytes!("../manifest.json");

/// L'essai remplace ce port par celui de son serveur.
const SERVER: &str = "http://127.0.0.1:55555";

struct Trial;

thread_local! {
    static PRESSES: Cell<u32> = const { Cell::new(0) };
}

/// Montre un résultat au test : l'hôte voit la luminosité demandée.
fn answer(value: usize) {
    send("answer", Command::SetBrightness(value.min(100) as u8)).unwrap();
}

/// Répond par le nombre de refus et de tranches, ou avec un titre interdit.
fn visited(visit: &Visit) {
    let read = |device, capability, end, step| measures(device, capability, 0, end, step);
    let refused = [
        read("lock", Capability::Temperature, 600, 300).err() == Some(history::Refusal::NotAllowed),
        read("sensor", Capability::Occupancy, 600, 300).err() == Some(history::Refusal::Invalid),
        read("sensor", Capability::Temperature, 600, 299).err() == Some(history::Refusal::Invalid),
        read("sensor", Capability::Temperature, i64::MAX, 300).err() == Some(history::Refusal::Invalid),
        energy(&[0, 3600]).err() == Some(history::Refusal::NotAllowed),
        day_start(2026, 13, 1, "nulle-part").is_none(),
    ];
    let points = read("sensor", Capability::Temperature, 600, 300).unwrap();
    let value = format!("{} {} {}", refused.into_iter().filter(|refused| *refused).count(), points.len(), visit.zone);
    let empty = visit.settings.iter().any(|setting| setting.name == "wrong");
    let figure = Content::Figure(Figure { value: if empty { String::new() } else { value }, detail: String::new() });
    let section = Section { title: None, label: "Essai".into(), controls: Vec::new(), contents: vec![figure] };
    let page = Page {
        text: None,
        now: None,
        controls: Vec::new(),
        arrangement: Arrangement::Grid,
        sections: vec![section],
        note: None,
        settings: visit.settings.clone(),
    };
    assert_eq!(screens::answer(visit.id, &page), if empty { Err(screens::Refusal::Empty) } else { Ok(()) });
    assert_eq!(screens::answer(visit.id, &page), Err(screens::Refusal::Gone));
}

impl Guest for Trial {
    fn start() -> Result<(), String> {
        log(Level::Info, "prête");
        if devices().iter().any(|device| device.name == "Refus") { Err("il manque un réglage".into()) } else { Ok(()) }
    }

    fn handle(event: Event) {
        match event {
            Event::Timer => answer(42),
            Event::Visited(visit) => visited(&visit),
            Event::Tapped(tap) => answer(if tap.card == "a" && tap.button == "ok" { 61 } else { 0 }),
            Event::Answered(answered) => match answered.response {
                Ok(response) => {
                    let named = response.headers.iter().any(|header| header.name == "x-trial");
                    answer(if named { response.body.len() } else { usize::from(response.status) / 10 })
                }
                Err(RequestFailure::Unreachable) => answer(91),
                Err(RequestFailure::TooSlow) => answer(92),
                Err(RequestFailure::TooBig) => answer(93),
            },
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
                    use genkano::extension::home::Refusal as R;
                    let expected = [R::UnknownDevice, R::UnknownDevice, R::Unsupported, R::NotAllowed, R::InvalidValue];
                    answer(refused.iter().zip(expected).filter(|(got, wanted)| **got == Err(*wanted)).count());
                }
                "flood" => answer((0..200).filter(|_| send("lamp", Command::SetPower(true)).is_ok()).count()),
                path @ ("/hello" | "/moved" | "/huge" | "/closed") => {
                    ask(&format!("{SERVER}{path}")).unwrap();
                }
                "elsewhere" => {
                    let urls = ["http://127.0.0.1:1", "https://example.com", "http://localhost"];
                    answer(urls.iter().filter(|url| ask(url) == Err(Refusal::NotAllowed)).count());
                }
                "many" => answer((0..10).filter(|_| ask(&format!("{SERVER}/slow")).is_ok()).count()),
                "place" => {
                    let place = place().unwrap();
                    answer((place.latitude * 10.0).round() as usize % 100);
                }
                "remember" => {
                    let known = saved().len();
                    assert!(save(&vec![7; known + 1]) && !save(&vec![7; 65 * 1024]));
                    answer(known);
                }
                "cards" => {
                    let card = |id: &str, title: &str| Card {
                        id: id.into(),
                        title: title.into(),
                        lines: vec![Line { label: "Essai".into(), value: "réussi".into(), important: true }],
                        buttons: vec![Button { id: "ok".into(), label: "D'accord".into() }],
                    };
                    show(&[card("a", "Essai")]).unwrap();
                    let refused = [
                        show(&[card("A", "Essai")]) == Err(Hidden::InvalidId),
                        show(&[card("a", " ")]) == Err(Hidden::Empty),
                        show(&[card("a", &"a".repeat(61))]) == Err(Hidden::TooLong),
                        show(&vec![card("a", "Essai"); 7]) == Err(Hidden::TooMany),
                    ];
                    answer(refused.into_iter().filter(|refused| *refused).count());
                }
                // Sa fiche ne demande ni appareils, ni réseau, ni automatisations.
                "provide" => {
                    provider::reachable(true);
                    let refused = [
                        provider::offer(&[]) == Err(provider::Refusal::NotAllowed),
                        controls::offer(&[]) == Err(controls::Refusal::NotAllowed),
                        mqtt::subscribe("a/#") == Err(mqtt::Refusal::NotAllowed),
                        mqtt::publish("a/b", b"1") == Err(mqtt::Refusal::NotAllowed),
                        matter::send("{}") == Err(matter::Refusal::NotAllowed),
                        esphome::send("7c:9e:bd:00:11:22", 7, &[]) == Err(esphome::Refusal::NotAllowed),
                        peers::open(&PeerLine { peer: "1".into(), port: 80 }) == Err(peers::Refusal::NotAllowed),
                        automation::tell("{}") == Err(automation::Refusal::NotAllowed),
                        sockets::open("127.0.0.1", 55555, None, &[]) == Err(sockets::Refusal::NotAllowed),
                    ];
                    answer(refused.into_iter().filter(|refused| *refused).count());
                }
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
            // Le jeton dit quoi répondre.
            Event::Exposing(asked) => match asked.token.as_str() {
                "refus" => tunnel::failed(asked.id, tunnel::Failure::NameTaken),
                "faux" => tunnel::opened(asked.id, &tunnel::Route { account: "../etc".into(), tunnel: "x".into() }),
                _ => tunnel::opened(
                    asked.id,
                    &tunnel::Route { account: asked.hostname.replace('.', ""), tunnel: asked.secret },
                ),
            },
            Event::Broker(_)
            | Event::Message(_)
            | Event::Matter(_)
            | Event::MatterMessage(_)
            | Event::EsphomeBoards(_)
            | Event::Esphome(_)
            | Event::EsphomeMessage(_)
            | Event::Peers(_)
            | Event::PeerOpened(_)
            | Event::PeerClosed(_)
            | Event::PeerData(_)
            | Event::Ordered(_)
            | Event::Asked(_)
            | Event::Automation(_)
            | Event::Linking(_)
            | Event::LinkingStopped(_)
            | Event::SocketOpened(_)
            | Event::SocketData(_)
            | Event::SocketClosed(_)
            | Event::Watched(_)
            | Event::Signaled(_)
            | Event::Unwatched(_)
            | Event::Adjusted(_)
            | Event::BluetoothOpened(_)
            | Event::BluetoothClosed(_)
            | Event::BluetoothAnswered(_) => {}
        }
    }
}

fn ask(url: &str) -> Result<u32, Refusal> {
    let headers = vec![Header { name: "x-asked".into(), value: "oui".into() }];
    fetch(&Request { method: Method::Post, url: url.into(), headers, body: b"bonjour".to_vec() })
}

#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    std::hint::black_box(recurse(depth + 1)) + depth
}

export!(Trial);
