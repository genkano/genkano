use std::collections::BTreeMap;

use genkano_link::local::{self, Card, Line, Output, Peer, Retry};
use genkano_link::{Health, Network, Node, Progress};
use genkano_model::{Capability, Command, Device, DeviceId, Percent, State};
use serde_json::{Value, json};

use crate::frame::{Message, Reader, written};

/// Le port de tous les appareils Google Cast.
pub const PORT: u16 = 8009;

const RECEIVER: &str = "receiver-0";
const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const CONTROL: &str = "urn:x-cast:com.google.cast.receiver";
const MEDIA: &str = "urn:x-cast:com.google.cast.media";

const PING_MS: u64 = 10_000;
/// Un appareil débranché ne ferme pas sa connexion.
const SILENCE_MS: u64 = 25_000;
/// Les cartes que l'hôte accepte d'une extension.
const MAX_CARDS: usize = 6;
/// Les commandes qui attendent une réponse d'un appareil.
const MAX_ASKED: usize = 100;

const NEXT_SUPPORTED: u64 = 64;
const PREVIOUS_SUPPORTED: u64 = 128;

/// Suit des appareils Google Cast.
#[derive(Default)]
pub struct Controller {
    players: BTreeMap<String, Player>,
    /// Le numéro de la dernière demande, unique pour tous les appareils.
    last_request: u64,
    cards: Vec<Card>,
}

#[derive(Default)]
struct Player {
    name: String,
    link: Link,
    retry: Retry,
    /// Le dernier essai de connexion a échoué.
    silent: bool,
    heard_ms: Option<u64>,
    reader: Reader,
    volume: Volume,
    app: Option<App>,
    /// La commande qui attend la réponse à chaque demande.
    asked: BTreeMap<u64, u64>,
}

#[derive(Default)]
enum Link {
    #[default]
    Opening,
    Waiting {
        until_ms: u64,
    },
    Open {
        ping_ms: u64,
        /// L'appareil a dit où il en est.
        known: bool,
    },
}

#[derive(Default)]
struct Volume {
    muted: bool,
    /// L'appareil est branché à un ampli qui règle lui-même le son.
    fixed: bool,
}

/// L'application qui joue.
#[derive(Default)]
struct App {
    transport: String,
    name: String,
    media: Option<Media>,
}

#[derive(Default)]
struct Media {
    session: i64,
    playing: bool,
    idle: bool,
    title: String,
    detail: String,
    commands: u64,
}

fn line(peer: &str) -> Line {
    Line { peer: peer.to_owned(), port: PORT }
}

fn device(peer: &str) -> Option<DeviceId> {
    DeviceId::new(peer).ok()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_owned()
}

impl Controller {
    fn next_request(&mut self) -> u64 {
        self.last_request += 1;
        self.last_request
    }

    /// Demande quelque chose à une partie de l'appareil.
    fn ask(&mut self, peer: &str, to: &str, namespace: &str, mut content: Value, order: Option<u64>) -> Output {
        let request = self.next_request();
        content["requestId"] = request.into();
        if let (Some(player), Some(order)) = (self.players.get_mut(peer), order) {
            player.asked.insert(request, order);
            // Un appareil qui ne répond jamais ne remplit pas la mémoire.
            if player.asked.len() > MAX_ASKED {
                player.asked.pop_first();
            }
        }
        Output::Send(line(peer), written(to, namespace, &content))
    }

    fn announce(&self) -> Vec<Output> {
        let devices = self.players.iter().filter_map(|(peer, player)| {
            Some(Device {
                id: device(peer)?,
                name: player.name.clone(),
                placement: None,
                capabilities: [Capability::Playing, Capability::Volume].into(),
                thermostat: None,
                actions: Default::default(),
            })
        });
        vec![Output::Devices(devices.collect()), self.network()]
    }

    fn network(&self) -> Output {
        let node = |(peer, player): (&String, &Player)| {
            let online = matches!(player.link, Link::Open { known: true, .. });
            Node {
                address: peer.clone(),
                name: player.name.clone(),
                product: None,
                progress: Progress::Ready,
                devices: device(peer).into_iter().collect(),
                health: Health {
                    silent: player.silent,
                    last_heard_ms: player.heard_ms.filter(|_| !online),
                    ..Health::default()
                },
                calls: Vec::new(),
            }
        };
        let nodes = self.players.iter().map(node).collect();
        Output::Network(Network { open_until_ms: None, availability: true, bluetooth: false, nodes })
    }

    /// Remplace les cartes, si elles ont changé.
    fn show(&mut self, outputs: &mut Vec<Output>) {
        let card = |(peer, player): (&String, &Player)| {
            let app = player.app.as_ref()?;
            let media = app.media.as_ref().filter(|media| !media.idle)?;
            let state = if media.playing { "En lecture" } else { "En pause" };
            let mut lines =
                vec![(if app.name.is_empty() { "Lecture" } else { &app.name }.to_owned(), state.to_owned())];
            for (label, value) in [("Titre", &media.title), ("De", &media.detail)] {
                if !value.is_empty() {
                    lines.push((label.to_owned(), value.clone()));
                }
            }
            let mut buttons = vec![if media.playing { ("pause", "Pause") } else { ("play", "Lecture") }];
            if media.commands & PREVIOUS_SUPPORTED != 0 {
                buttons.insert(0, ("previous", "Précédent"));
            }
            if media.commands & NEXT_SUPPORTED != 0 {
                buttons.push(("next", "Suivant"));
            }
            Some(Card { id: peer.clone(), title: player.name.clone(), lines, buttons })
        };
        let cards: Vec<_> = self.players.iter().filter_map(card).take(MAX_CARDS).collect();
        if cards != self.cards {
            self.cards.clone_from(&cards);
            outputs.push(Output::Cards(cards));
        }
    }

    /// Ferme et attend avant de recommencer.
    fn lose(&mut self, peer: &str, now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        let was_known = matches!(player.link, Link::Open { known: true, .. });
        let was_silent = std::mem::replace(&mut player.silent, true);
        if was_known {
            player.retry = Retry::default();
        }
        player.link = Link::Waiting { until_ms: player.retry.next(now_ms) };
        player.reader = Reader::default();
        player.app = None;
        let failed = std::mem::take(&mut player.asked).into_values();
        let mut out: Vec<_> = failed.map(|order| Output::Failed(order, "l'appareil s'est déconnecté".into())).collect();
        out.extend(device(peer).map(|device| Output::Available(device, false)));
        if !was_silent {
            out.push(self.network());
        }
        self.show(&mut out);
        out
    }

    fn message(&mut self, peer: &str, message: Message, now_ms: u64) -> Vec<Output> {
        let Message { from, namespace, content } = message;
        let kind = content["type"].as_str().unwrap_or_default();
        let Some(player) = self.players.get_mut(peer) else { return Vec::new() };
        let asked = content["requestId"].as_u64().and_then(|request| player.asked.remove(&request));
        let mut out = match (namespace.as_str(), kind) {
            (HEARTBEAT, "PING") => {
                return vec![Output::Send(line(peer), written(&from, HEARTBEAT, &json!({"type": "PONG"})))];
            }
            (CONTROL, "RECEIVER_STATUS") => self.receiver(peer, &content["status"], now_ms),
            (MEDIA, "MEDIA_STATUS") => self.media(peer, &from, &content["status"]),
            (CONNECTION, "CLOSE") if from == RECEIVER => {
                let mut out = vec![Output::Close(line(peer))];
                out.extend(self.lose(peer, now_ms));
                return out;
            }
            // L'application s'est fermée.
            (CONNECTION, "CLOSE") => {
                if player.app.as_ref().is_some_and(|app| app.transport == from) {
                    player.app = None;
                    self.playing(peer).into_iter().collect()
                } else {
                    Vec::new()
                }
            }
            (_, "INVALID_REQUEST" | "INVALID_PLAYER_STATE" | "LOAD_FAILED" | "LOAD_CANCELLED") => {
                asked.map(|order| Output::Failed(order, "l'appareil a refusé la commande".into())).into_iter().collect()
            }
            _ => Vec::new(),
        };
        self.show(&mut out);
        out
    }

    fn receiver(&mut self, peer: &str, status: &Value, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let (Some(player), Some(id)) = (self.players.get_mut(peer), device(peer)) else { return out };
        let fresh = matches!(player.link, Link::Open { known: false, .. });
        if fresh {
            player.link = Link::Open { ping_ms: now_ms + PING_MS, known: true };
            player.silent = false;
            player.retry = Retry::default();
            out.push(Output::Available(id.clone(), true));
        }
        if let Some(level) = status["volume"]["level"].as_f64() {
            let muted = status["volume"]["muted"].as_bool().unwrap_or(false);
            player.volume = Volume { muted, fixed: status["volume"]["controlType"] == "fixed" };
            let heard = if muted { 0.0 } else { level.clamp(0.0, 1.0) * 100.0 };
            out.extend(Percent::new(heard.round() as u8).ok().map(|level| Output::State(id, State::Volume(level))));
        }
        // L'écran d'accueil est aussi une application, mais elle ne joue rien.
        let plays = |app: &&Value| {
            app["namespaces"].as_array().is_some_and(|all| all.iter().any(|namespace| namespace["name"] == MEDIA))
        };
        let app = status["applications"].as_array().and_then(|apps| apps.iter().find(plays));
        let transport = app.map(|app| text(&app["transportId"])).filter(|transport| !transport.is_empty());
        let known = player.app.as_ref().map(|app| app.transport.clone());
        if transport != known {
            let name = app.map(|app| text(&app["displayName"])).unwrap_or_default();
            player.app = transport.clone().map(|transport| App { transport, name, media: None });
            out.extend(self.playing(peer));
            if let Some(transport) = transport {
                out.push(Output::Send(line(peer), written(&transport, CONNECTION, &json!({"type": "CONNECT"}))));
                out.push(self.ask(peer, &transport, MEDIA, json!({"type": "GET_STATUS"}), None));
            }
        } else if fresh {
            out.extend(self.playing(peer));
        }
        if fresh {
            out.push(self.network());
        }
        out
    }

    fn media(&mut self, peer: &str, from: &str, statuses: &Value) -> Vec<Output> {
        let app = self.players.get_mut(peer).and_then(|player| player.app.as_mut());
        let Some(app) = app.filter(|app| app.transport == from) else { return Vec::new() };
        let Some(status) = statuses.as_array().and_then(|all| all.first()) else {
            app.media = None;
            return self.playing(peer).into_iter().collect();
        };
        let session = status["mediaSessionId"].as_i64().unwrap_or_default();
        // Ce que l'appareil ne répète pas n'a pas changé.
        let known = app.media.take().filter(|media| media.session == session);
        let mut media = known.unwrap_or_else(|| Media { session, ..Media::default() });
        if let Some(state) = status["playerState"].as_str() {
            media.playing = matches!(state, "PLAYING" | "BUFFERING" | "LOADING");
            media.idle = state == "IDLE";
        }
        if let Some(commands) = status["supportedMediaCommands"].as_u64() {
            media.commands = commands;
        }
        if let Some(metadata) = status["media"].get("metadata") {
            let first = |keys: &[&str]| keys.iter().map(|key| text(&metadata[key])).find(|text| !text.is_empty());
            media.title = first(&["title"]).unwrap_or_default();
            media.detail = first(&["artist", "albumArtist", "subtitle", "seriesTitle", "studio"]).unwrap_or_default();
        }
        app.media = Some(media);
        self.playing(peer).into_iter().collect()
    }

    /// Ce que l'appareil joue, ou non.
    fn playing(&self, peer: &str) -> Option<Output> {
        let media = self.players.get(peer)?.app.as_ref().and_then(|app| app.media.as_ref());
        Some(Output::State(device(peer)?, State::Playing(media.is_some_and(|media| media.playing))))
    }

    /// Parle à l'application qui joue.
    fn act(&mut self, peer: &str, mut content: Value, order: Option<u64>) -> Option<Output> {
        let app = self.players.get(peer)?.app.as_ref()?;
        let media = app.media.as_ref().filter(|media| !media.idle)?;
        content["mediaSessionId"] = media.session.into();
        let transport = app.transport.clone();
        Some(self.ask(peer, &transport, MEDIA, content, order))
    }
}

impl local::Controller for Controller {
    fn peers(&mut self, peers: Vec<Peer>, _: u64) -> Vec<Output> {
        self.players.retain(|id, _| peers.iter().any(|peer| peer.id == *id));
        let mut out = Vec::new();
        for Peer { id, name } in peers {
            if !self.players.contains_key(&id) {
                out.push(Output::Open(line(&id)));
            }
            self.players.entry(id).or_default().name = name;
        }
        let mut all = vec![Output::Online(true)];
        all.extend(self.announce());
        all.extend(out);
        self.show(&mut all);
        all
    }

    fn opened(&mut self, line: &Line, _: &[u8], now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(&line.peer) else { return Vec::new() };
        player.link = Link::Open { ping_ms: now_ms + PING_MS, known: false };
        player.heard_ms = Some(now_ms);
        player.reader = Reader::default();
        let hello = written(RECEIVER, CONNECTION, &json!({"type": "CONNECT"}));
        let status = self.ask(&line.peer, RECEIVER, CONTROL, json!({"type": "GET_STATUS"}), None);
        vec![Output::Send(line.clone(), hello), status]
    }

    fn closed(&mut self, line: &Line, now_ms: u64) -> Vec<Output> {
        self.lose(&line.peer, now_ms)
    }

    fn received(&mut self, line: &Line, data: &[u8], now_ms: u64) -> Vec<Output> {
        let Some(player) = self.players.get_mut(&line.peer) else { return Vec::new() };
        player.heard_ms = Some(now_ms);
        let Ok(messages) = player.reader.read(data) else {
            let mut out = vec![Output::Close(line.clone())];
            out.push(Output::Warning(format!("{} : ce qui répond n'est pas un appareil Google Cast", player.name)));
            out.extend(self.lose(&line.peer, now_ms));
            return out;
        };
        messages.into_iter().flat_map(|message| self.message(&line.peer, message, now_ms)).collect()
    }

    fn command(&mut self, order: u64, device: &DeviceId, command: Command, _: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Failed(order, reason.into())];
        let peer = device.as_str();
        let Some(player) = self.players.get(peer) else { return failed("l'appareil est inconnu") };
        if !matches!(player.link, Link::Open { known: true, .. }) {
            return failed("l'appareil n'est pas joignable");
        }
        match command {
            Command::SetPlaying(playing) => {
                let content = json!({"type": if playing { "PLAY" } else { "PAUSE" }});
                match self.act(peer, content, Some(order)) {
                    Some(sent) => vec![Output::Sent(order, State::Playing(playing)), sent],
                    // Déjà silencieux : rien à envoyer, et rien ne le confirmerait.
                    None if !playing => {
                        let told = Output::State(device.clone(), State::Playing(false));
                        vec![Output::Sent(order, State::Playing(false)), told]
                    }
                    None => failed("rien n'est en cours : lance d'abord une lecture depuis une application"),
                }
            }
            Command::SetVolume(_) if player.volume.fixed => failed("cet appareil ne règle pas son volume"),
            Command::SetVolume(level) => {
                let muted = player.volume.muted;
                let mut out = vec![Output::Sent(order, State::Volume(level))];
                let mut set = |volume, order| {
                    let content = json!({"type": "SET_VOLUME", "volume": volume});
                    out.push(self.ask(peer, RECEIVER, CONTROL, content, order));
                };
                // L'appareil règle l'un ou l'autre, jamais les deux à la fois.
                if muted && level.get() > 0 {
                    set(json!({"muted": false}), None);
                }
                set(json!({"level": f64::from(level.get()) / 100.0}), Some(order));
                out
            }
            _ => failed("l'appareil ne sait pas exécuter la commande"),
        }
    }

    fn tapped(&mut self, card: &str, button: &str) -> Vec<Output> {
        let content = match button {
            "play" => json!({"type": "PLAY"}),
            "pause" => json!({"type": "PAUSE"}),
            "next" => json!({"type": "QUEUE_NEXT"}),
            "previous" => json!({"type": "QUEUE_PREV"}),
            _ => return Vec::new(),
        };
        self.act(card, content, None).into_iter().collect()
    }

    fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let peers: Vec<_> = self.players.keys().cloned().collect();
        for peer in peers {
            let Some(player) = self.players.get_mut(&peer) else { continue };
            match &mut player.link {
                Link::Waiting { until_ms } if *until_ms <= now_ms => {
                    player.link = Link::Opening;
                    out.push(Output::Open(line(&peer)));
                }
                Link::Open { ping_ms, .. } if *ping_ms <= now_ms => {
                    if player.heard_ms.is_none_or(|heard| now_ms.saturating_sub(heard) >= SILENCE_MS) {
                        out.push(Output::Close(line(&peer)));
                        out.extend(self.lose(&peer, now_ms));
                        continue;
                    }
                    *ping_ms = now_ms + PING_MS;
                    out.push(Output::Send(line(&peer), written(RECEIVER, HEARTBEAT, &json!({"type": "PING"}))));
                }
                _ => {}
            }
        }
        out
    }

    fn wake_ms(&self) -> Option<u64> {
        let at = |player: &Player| match player.link {
            Link::Opening => None,
            Link::Waiting { until_ms } => Some(until_ms),
            Link::Open { ping_ms, .. } => Some(ping_ms),
        };
        self.players.values().filter_map(at).min()
    }
}

#[cfg(test)]
mod tests {
    use genkano_link::local::Controller as _;

    use super::*;

    const APP: &str = "pid-1";

    fn from(sender: &str, namespace: &str, content: Value) -> Vec<u8> {
        // L'expéditeur et le destinataire ont le même format : seul le premier est relu.
        let bytes = written("sender-0", namespace, &content);
        let body = &bytes[4..];
        let mut fields: Vec<u8> = vec![0x12, sender.len() as u8];
        fields.extend(sender.as_bytes());
        // Un champ répété remplace le premier.
        let body = [body, &fields].concat();
        [&(body.len() as u32).to_be_bytes()[..], &body].concat()
    }

    fn sent(outputs: &[Output]) -> Vec<Value> {
        let read = |output: &Output| match output {
            Output::Send(_, bytes) => Reader::default().read(bytes).unwrap().pop().map(|message| message.content),
            _ => None,
        };
        outputs.iter().filter_map(read).collect()
    }

    fn states(outputs: &[Output]) -> Vec<State> {
        let state = |output: &Output| match output {
            Output::State(_, state) => Some(*state),
            _ => None,
        };
        outputs.iter().filter_map(state).collect()
    }

    fn percent(value: u8) -> Percent {
        Percent::new(value).unwrap()
    }

    fn status(level: f64, muted: bool, app: bool) -> Vec<u8> {
        let playing = json!([{"transportId": APP, "displayName": "Spotify", "namespaces": [{"name": MEDIA}]}]);
        let idle = json!([{"transportId": "home", "displayName": "Backdrop", "namespaces": [{"name": "urn:x"}]}]);
        let applications = if app { playing } else { idle };
        let content = json!({"type": "RECEIVER_STATUS", "requestId": 0, "status": {
            "applications": applications, "volume": {"level": level, "muted": muted}}});
        from(RECEIVER, CONTROL, content)
    }

    fn playing(state: &str) -> Vec<u8> {
        let content = json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [{
            "mediaSessionId": 3, "playerState": state, "supportedMediaCommands": 64 | 128 | 1,
            "media": {"metadata": {"title": "Alegría", "artist": "Cirque du Soleil"}}}]});
        from(APP, MEDIA, content)
    }

    fn joined() -> Controller {
        let mut cast = Controller::default();
        let out = cast.peers(vec![Peer { id: "4".into(), name: "Salon".into() }], 0);
        assert_eq!(out[0], Output::Online(true));
        assert!(out.contains(&Output::Open(line("4"))));
        let hello = sent(&cast.opened(&line("4"), &[], 0));
        assert_eq!([&hello[0]["type"], &hello[1]["type"]], ["CONNECT", "GET_STATUS"]);
        let out = cast.received(&line("4"), &status(0.35, false, true), 10);
        assert!(out.contains(&Output::Available(device("4").unwrap(), true)));
        assert_eq!(states(&out), [State::Volume(percent(35)), State::Playing(false)]);
        assert_eq!(sent(&out)[1]["type"], "GET_STATUS");
        cast
    }

    #[test]
    fn a_track_is_followed_and_paused() {
        let mut cast = joined();
        let id = device("4").unwrap();
        let out = cast.received(&line("4"), &playing("PLAYING"), 20);
        assert_eq!(states(&out), [State::Playing(true)]);
        let Some(Output::Cards(cards)) = out.last() else { panic!("{out:?}") };
        assert_eq!(cards[0].lines[1], ("Titre".into(), "Alegría".into()));
        assert_eq!(cards[0].buttons.iter().map(|button| button.0).collect::<Vec<_>>(), ["previous", "pause", "next"]);

        let out = cast.command(9, &id, Command::SetPlaying(false), 30);
        assert_eq!(out[0], Output::Sent(9, State::Playing(false)));
        let asked = &sent(&out)[0];
        assert_eq!((&asked["type"], &asked["mediaSessionId"]), (&json!("PAUSE"), &json!(3)));
        // Une nouvelle partielle garde le titre déjà connu.
        let partial = json!({"type": "MEDIA_STATUS", "status": [{"mediaSessionId": 3, "playerState": "PAUSED"}]});
        let out = cast.received(&line("4"), &from(APP, MEDIA, partial), 40);
        assert_eq!(states(&out), [State::Playing(false)]);
        assert!(matches!(out.last(), Some(Output::Cards(cards)) if cards[0].lines[1].1 == "Alegría"));

        assert_eq!(sent(&cast.tapped("4", "next"))[0]["type"], "QUEUE_NEXT");
        assert!(cast.tapped("4", "autre").is_empty() && cast.tapped("5", "next").is_empty());

        // L'application se ferme : plus rien à lancer.
        let out = cast.received(&line("4"), &from(APP, CONNECTION, json!({"type": "CLOSE"})), 50);
        assert_eq!(states(&out), [State::Playing(false)]);
        assert_eq!(out.last(), Some(&Output::Cards(Vec::new())));
        assert!(matches!(cast.command(10, &id, Command::SetPlaying(true), 60)[..], [Output::Failed(10, _)]));
        let out = cast.command(11, &id, Command::SetPlaying(false), 60);
        assert_eq!(out[1], Output::State(id, State::Playing(false)));
    }

    #[test]
    fn a_refusal_reaches_its_command() {
        let mut cast = joined();
        cast.received(&line("4"), &playing("PAUSED"), 20);
        let out = cast.command(9, &device("4").unwrap(), Command::SetPlaying(true), 30);
        let request = &sent(&out)[0]["requestId"];
        let refusal = json!({"type": "INVALID_REQUEST", "requestId": request});
        let out = cast.received(&line("4"), &from(APP, MEDIA, refusal.clone()), 40);
        assert!(matches!(out[..], [Output::Failed(9, _)]));
        assert!(cast.received(&line("4"), &from(APP, MEDIA, refusal), 50).is_empty());
    }

    #[test]
    fn the_volume_wakes_a_muted_speaker() {
        let mut cast = joined();
        let id = device("4").unwrap();
        assert_eq!(sent(&cast.command(1, &id, Command::SetVolume(percent(20)), 0))[0]["volume"], json!({"level": 0.2}));
        let out = cast.received(&line("4"), &status(0.35, true, true), 10);
        assert_eq!(states(&out), [State::Volume(percent(0))]);
        let out = sent(&cast.command(2, &id, Command::SetVolume(percent(20)), 0));
        assert_eq!([&out[0]["volume"], &out[1]["volume"]], [&json!({"muted": false}), &json!({"level": 0.2})]);
        assert!(matches!(cast.command(3, &id, Command::SetPower(true), 0)[..], [Output::Failed(3, _)]));
    }

    #[test]
    fn a_lost_speaker_is_tried_again() {
        let mut cast = joined();
        let id = device("4").unwrap();
        assert_eq!(
            sent(&cast.received(&line("4"), &from(RECEIVER, HEARTBEAT, json!({"type": "PING"})), 11))[0]["type"],
            "PONG"
        );
        assert_eq!(sent(&cast.timer(PING_MS + 10))[0]["type"], "PING");
        // Plus aucune réponse : la connexion est abandonnée.
        cast.timer(2 * PING_MS + 10);
        let out = cast.timer(3 * PING_MS + 10);
        assert_eq!(out[0], Output::Close(line("4")));
        assert!(out.contains(&Output::Available(id.clone(), false)));
        assert!(matches!(cast.command(1, &id, Command::SetVolume(percent(20)), 0)[..], [Output::Failed(1, _)]));
        let mut waits = Vec::new();
        for _ in 0..7 {
            let at = cast.wake_ms().unwrap();
            assert_eq!(cast.timer(at), [Output::Open(line("4"))]);
            assert_eq!(cast.wake_ms(), None);
            cast.closed(&line("4"), at);
            waits.push(cast.wake_ms().unwrap() - at);
        }
        assert_eq!(waits, [4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000]);
        // Retiré, il est oublié.
        let out = cast.peers(Vec::new(), 0);
        assert_eq!(out[1], Output::Devices(Vec::new()));
        assert_eq!(cast.wake_ms(), None);
    }

    #[test]
    fn something_else_is_left_alone() {
        let mut cast = joined();
        let out = cast.received(&line("4"), b"HTTP/1.1 400 Bad Request", 20);
        assert_eq!(out[0], Output::Close(line("4")));
        for content in [json!(null), json!({"type": 3}), json!({"type": "RECEIVER_STATUS", "status": [{"volume": 3}]})]
        {
            cast.received(&line("4"), &from(RECEIVER, CONTROL, content), 30);
        }
    }
}
