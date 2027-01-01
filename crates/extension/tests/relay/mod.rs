//! Un relais Bluetooth simulé : un appareil ESPHome qui parle en clair, pour les essais.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use genkano_esphome::bluetooth::simulated::{Asked, asked};
use genkano_esphome::session::Message;
use genkano_esphome::wire::{Writer, put_varint, varint};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{interval, sleep};

/// Répond à ce qu'on demande au relais. Il répète ses annonces deux fois par seconde.
type Answer = Arc<Mutex<dyn FnMut(Asked) -> Vec<Message> + Send>>;

/// Lance un relais et rend son port.
pub async fn relay(mac: &'static str, answer: impl FnMut(Asked) -> Vec<Message> + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer: Answer = Arc::new(Mutex::new(answer));
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            tokio::spawn(serve(stream, mac, Arc::clone(&answer)));
        }
    });
    port
}

async fn serve(mut stream: TcpStream, mac: &str, answer: Answer) {
    let (mut received, mut listening) = (Vec::new(), false);
    let mut adverts = interval(Duration::from_millis(500));
    loop {
        while let Some((length, (kind, rest))) =
            received.get(1..).and_then(varint).and_then(|(length, rest)| Some((length as usize, varint(rest)?)))
            && let Some(payload) = rest.get(..length)
        {
            let (kind, payload) = (kind as u32, payload.to_vec());
            let used = received.len() - rest.len() + length;
            received.drain(..used);
            let answers = match kind {
                1 => vec![(2, Writer::default().number(1, 1_u32).done())],
                9 => vec![(10, Writer::default().text(2, "relais").text(3, mac).text(13, "Relais").done())],
                11 => vec![(19, Vec::new())],
                7 => vec![(8, Vec::new())],
                _ => match asked(kind, &payload) {
                    Some(Asked::Listen) => {
                        listening = true;
                        Vec::new()
                    }
                    Some(asked) => answer.lock().unwrap()(asked),
                    None => Vec::new(),
                },
            };
            if !send(&mut stream, answers).await {
                return;
            }
        }
        tokio::select! {
            read = stream.read_buf(&mut received) => if !matches!(read, Ok(1..)) { return },
            _ = adverts.tick(), if listening => {
                let heard = answer.lock().unwrap()(Asked::Listen);
                // Un appareil perdu se voit à la coupure du relais.
                if heard.iter().any(|(kind, _)| *kind == CUT) {
                    sleep(Duration::from_millis(50)).await;
                    return;
                }
                if !send(&mut stream, heard).await {
                    return;
                }
            }
        }
    }
}

/// Un faux message, qui fait couper la connexion par le relais.
pub const CUT: u32 = 0;

async fn send(stream: &mut TcpStream, messages: Vec<Message>) -> bool {
    for (kind, payload) in messages {
        let mut frame = vec![0];
        put_varint(&mut frame, payload.len() as u64);
        put_varint(&mut frame, kind.into());
        frame.extend(payload);
        if stream.write_all(&frame).await.is_err() {
            return false;
        }
    }
    true
}
