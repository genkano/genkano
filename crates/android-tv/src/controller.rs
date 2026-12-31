use std::collections::BTreeMap;

use genkano_link::local::{self, Card, Line, Output, Peer, Retry};
use genkano_link::{Health, Network, Node, Progress, Request, RequestError, ShownCode};
use genkano_model::{Capability, Command, Device, DeviceId, Percent, State};
use sha2::{Digest, Sha256};

use crate::frame::Reader;
use crate::remote::{self, Key, Volume};
use crate::{PAIRING_PORT, REMOTE_PORT, pairing};

/// Un téléviseur parle toutes les cinq secondes.
const SILENCE_MS: u64 = 16_000;
/// Le temps laissé au téléviseur pour chaque étape de l'association.
const PAIRING_MS: u64 = 15_000;
/// Un code oublié à l'écran n'y reste pas toujours.
const SHOWN_MS: u64 = 5 * 60_000;
/// Après ces refus de suite, Genkano vérifie s'il est encore reconnu.
const REFUSALS: u32 = 3;
/// Le temps laissé au téléviseur pour annoncer son nouveau volume.
const VOLUME_MS: u64 = 2_000;
const VOLUME_TRIES: u32 = 3;
/// Les appuis envoyés d'un coup vers un volume éloigné.
const MAX_PRESSES: u32 = 10;
/// Les cartes que l'hôte accepte d'une extension.
const MAX_CARDS: usize = 6;

/// Suit des téléviseurs Android TV.
pub struct Controller {
    /// Le certificat montré aux téléviseurs.
    own: Vec<u8>,
    /// L'empreinte du certificat de chaque téléviseur relié. Vide jusqu'à la
    /// première connexion, absente si aucun code n'a encore été accepté.
    trusted: BTreeMap<String, Option<String>>,
    televisions: BTreeMap<String, Television>,
    cards: Vec<Card>,
}

#[derive(Default)]
struct Television {
    name: String,
    product: Option<String>,
    stage: Stage,
    retry: Retry,
    /// Le dernier essai de connexion a échoué.
    silent: bool,
    refusals: u32,
    heard_ms: Option<u64>,
    reader: Reader,
    /// Le certificat montré par le téléviseur sur cette connexion.
    certificate: Vec<u8>,
    features: u64,
    on: Option<bool>,
    volume: Option<Volume>,
    target: Option<Target>,
    /// Une demande qui attend le téléviseur.
    ask: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    /// Un code est nécessaire, et aucun n'est à l'écran.
    #[default]
    Unpaired,
    /// L'association est en cours.
    Pairing {
        shown: bool,
        until_ms: u64,
    },
    /// Vérifie si le téléviseur est là, sans rien lui demander.
    Probing,
    Opening,
    Waiting {
        until_ms: u64,
    },
    /// La télécommande est reliée. Le téléviseur a dit, ou non, s'il est allumé.
    Open {
        known: bool,
    },
}

/// Le volume voulu, dans les crans du téléviseur.
struct Target {
    level: u32,
    /// Les annonces attendues avant d'appuyer encore.
    owed: u32,
    until_ms: u64,
    tries: u32,
}

fn line(peer: &str, port: u16) -> Line {
    Line { peer: peer.to_owned(), port }
}

fn device(peer: &str) -> Option<DeviceId> {
    DeviceId::new(peer).ok()
}

fn fingerprint(certificate: &[u8]) -> String {
    Sha256::digest(certificate).iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Volume {
    fn percent(self) -> Option<Percent> {
        if self.muted {
            return Percent::new(0).ok();
        }
        let level = u64::from(self.level.min(self.max));
        let percent = (level * 100 + u64::from(self.max) / 2).checked_div(self.max.into())?;
        Percent::new(u8::try_from(percent).ok()?).ok()
    }
}

impl Television {
    fn progress(&self) -> Progress {
        match self.stage {
            Stage::Pairing { shown: false, .. } => Progress::Joining,
            Stage::Unpaired | Stage::Pairing { .. } => Progress::NeedsCode,
            _ => Progress::Ready,
        }
    }

    fn answer(&mut self, result: Result<(), RequestError>) -> Option<Output> {
        self.ask.take().map(|ask| Output::Answer(ask, result))
    }

    /// Montre un code à l'écran du téléviseur.
    fn pair(&mut self, peer: &str, now_ms: u64) -> Output {
        self.stage = Stage::Pairing { shown: false, until_ms: now_ms + PAIRING_MS };
        self.reader = Reader::default();
        Output::Open(line(peer, PAIRING_PORT))
    }

    /// Les prochains appuis vers le volume voulu.
    fn approach(&mut self, peer: &str, now_ms: u64) -> Vec<Output> {
        let (Some(target), Some(volume)) = (&mut self.target, self.volume) else { return Vec::new() };
        let distance = volume.level.abs_diff(target.level);
        let (key, count) = match (volume.muted, distance) {
            // La touche du silence le coupe et le rend.
            (true, _) => (Key::Mute, 1),
            (false, 0) => {
                self.target = None;
                return Vec::new();
            }
            // La moitié du chemin : certains téléviseurs avancent de deux crans.
            _ => {
                let key = if volume.level < target.level { Key::VolumeUp } else { Key::VolumeDown };
                (key, (distance / 2).clamp(1, MAX_PRESSES))
            }
        };
        target.owed = count;
        target.until_ms = now_ms + VOLUME_MS;
        (0..count).map(|_| Output::Send(line(peer, REMOTE_PORT), remote::press(key))).collect()
    }
}

impl Controller {
    /// Reprend avec ce que rend [`saved`](local::Controller::saved), et le
    /// certificat à montrer aux téléviseurs.
    pub fn new(saved: &[u8], own: Vec<u8>) -> Self {
        let trusted = serde_json::from_slice(saved).unwrap_or_default();
        Self { own, trusted, televisions: BTreeMap::new(), cards: Vec::new() }
    }

    fn announce(&self) -> Vec<Output> {
        let devices = self.televisions.iter().filter(|(_, tv)| tv.progress() == Progress::Ready);
        let devices = devices.filter_map(|(peer, tv)| {
            Some(Device {
                id: device(peer)?,
                name: tv.name.clone(),
                placement: None,
                capabilities: [Capability::Power, Capability::Volume].into(),
                thermostat: None,
                actions: Default::default(),
            })
        });
        vec![Output::Devices(devices.collect()), self.network()]
    }

    fn network(&self) -> Output {
        let node = |(peer, tv): (&String, &Television)| {
            let progress = tv.progress();
            let online = matches!(tv.stage, Stage::Open { known: true });
            Node {
                address: peer.clone(),
                name: tv.name.clone(),
                product: tv.product.clone(),
                progress,
                devices: device(peer).into_iter().filter(|_| progress == Progress::Ready).collect(),
                health: Health {
                    silent: tv.silent,
                    last_heard_ms: tv.heard_ms.filter(|_| !online),
                    ..Health::default()
                },
                calls: Vec::new(),
            }
        };
        let nodes = self.televisions.iter().map(node).collect();
        Output::Network(Network { open_until_ms: None, availability: true, bluetooth: false, nodes })
    }

    /// Remplace les cartes, si elles ont changé.
    fn show(&mut self) -> Option<Output> {
        let shown = |(_, tv): &(&String, &Television)| tv.on == Some(true);
        let card = |(peer, tv): (&String, &Television)| Card {
            id: peer.clone(),
            title: tv.name.clone(),
            lines: vec![("Téléviseur".into(), "Allumé".into())],
            buttons: vec![("home", "Accueil"), ("back", "Retour"), ("play", "Lecture ou pause")],
        };
        let cards: Vec<_> = self.televisions.iter().filter(shown).map(card).take(MAX_CARDS).collect();
        (cards != self.cards).then(|| {
            self.cards.clone_from(&cards);
            Output::Cards(cards)
        })
    }

    /// Le téléviseur ne connaît pas, ou plus, Genkano. Il faudra un code.
    fn unpair(&mut self, peer: &str, error: RequestError) -> Vec<Output> {
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        tv.stage = Stage::Unpaired;
        tv.on = None;
        tv.target = None;
        let mut out: Vec<_> = tv.answer(Err(error)).into_iter().collect();
        if self.trusted.insert(peer.to_owned(), None).flatten().is_some() {
            out.push(Output::Save);
        }
        out.extend(self.announce());
        out.extend(self.show());
        out
    }

    /// La connexion s'est coupée, ou ne s'est pas ouverte.
    fn lose(&mut self, peer: &str, now_ms: u64) -> Vec<Output> {
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        if tv.stage == (Stage::Open { known: true }) {
            tv.retry = Retry::default();
            tv.refusals = 0;
        }
        tv.on = None;
        tv.target = None;
        tv.refusals += 1;
        let mut out = Vec::new();
        if tv.refusals.is_multiple_of(REFUSALS) {
            tv.stage = Stage::Probing;
            out.push(Output::Open(line(peer, PAIRING_PORT)));
        } else {
            tv.stage = Stage::Waiting { until_ms: tv.retry.next(now_ms) };
        }
        out.extend(device(peer).map(|device| Output::Available(device, false)));
        if !std::mem::replace(&mut tv.silent, true) {
            out.push(self.network());
        }
        out.extend(self.show());
        out
    }

    fn pairing(&mut self, peer: &str, message: &[u8], now_ms: u64) -> Vec<Output> {
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        let on = line(peer, PAIRING_PORT);
        match pairing::heard(message) {
            pairing::Heard::Reply(reply) => vec![Output::Send(on, reply)],
            pairing::Heard::Shown => {
                tv.stage = Stage::Pairing { shown: true, until_ms: now_ms + SHOWN_MS };
                tv.silent = false;
                let answer = tv.answer(Ok(()));
                answer.into_iter().chain([self.network()]).collect()
            }
            pairing::Heard::Accepted => {
                tv.stage = Stage::Opening;
                tv.refusals = 0;
                tv.retry = Retry::default();
                let answer = tv.answer(Ok(()));
                self.trusted.insert(peer.to_owned(), Some(String::new()));
                let mut out = vec![Output::Close(on), Output::Save];
                out.extend(self.announce());
                out.push(Output::Open(line(peer, REMOTE_PORT)));
                out.extend(answer);
                out
            }
            pairing::Heard::WrongCode => {
                let answer = tv.answer(Err(RequestError::InvalidCode));
                let again = tv.pair(peer, now_ms);
                answer.into_iter().chain([again]).collect()
            }
            pairing::Heard::Refused => {
                let warning = format!("{} : le téléviseur a refusé l'association", tv.name);
                let mut out = vec![Output::Close(on), Output::Warning(warning)];
                out.extend(self.unpair(peer, RequestError::Refused));
                out
            }
        }
    }

    fn remote(&mut self, peer: &str, message: &[u8], now_ms: u64) -> Vec<Output> {
        let (Some(tv), Some(id)) = (self.televisions.get_mut(peer), device(peer)) else { return Vec::new() };
        let on = line(peer, REMOTE_PORT);
        match remote::heard(message, tv.features) {
            remote::Heard::Hello { product, features, reply } => {
                tv.features = features;
                let product = Some(product).filter(|product| !product.is_empty());
                let mut out = vec![Output::Send(on, reply)];
                if tv.product != product {
                    tv.product = product;
                    out.push(self.network());
                }
                out
            }
            remote::Heard::Reply(reply) => vec![Output::Send(on, reply)],
            remote::Heard::On(lit) => {
                tv.on = Some(lit);
                let fresh =
                    std::mem::replace(&mut tv.stage, Stage::Open { known: true }) != Stage::Open { known: true };
                let mut out = Vec::new();
                if fresh {
                    tv.silent = false;
                    out.push(Output::Available(id.clone(), true));
                    // La première connexion suit le code : c'est bien ce téléviseur.
                    let shown = fingerprint(&tv.certificate);
                    if let Some(Some(known)) = self.trusted.get_mut(peer)
                        && known.is_empty()
                    {
                        *known = shown;
                        out.push(Output::Save);
                    }
                    out.push(self.network());
                }
                out.push(Output::State(id, State::Power(lit)));
                out.extend(self.show());
                out
            }
            remote::Heard::Volume(volume) => {
                tv.volume = Some(volume);
                let mut out: Vec<_> =
                    volume.percent().map(|level| Output::State(id, State::Volume(level))).into_iter().collect();
                if let Some(target) = &mut tv.target {
                    target.tries = 0;
                    target.owed = target.owed.saturating_sub(1);
                    if target.owed == 0 || volume.level == target.level {
                        out.extend(tv.approach(peer, now_ms));
                    }
                }
                out
            }
            remote::Heard::Nothing => Vec::new(),
        }
    }

    /// Un administrateur donne le code affiché, ou en demande un nouveau.
    fn pair(&mut self, ask: u64, peer: &str, code: Option<ShownCode>, now_ms: u64) -> Vec<Output> {
        let refused = |error| vec![Output::Answer(ask, Err(error))];
        let Some(tv) = self.televisions.get_mut(peer) else { return refused(RequestError::UnknownNode) };
        // Une seule demande à la fois : la nouvelle remplace l'ancienne.
        let mut out: Vec<_> = tv.answer(Err(RequestError::Refused)).into_iter().collect();
        match (tv.stage, code) {
            (Stage::Pairing { shown: true, .. }, Some(code)) => {
                match pairing::secret(&code, &self.own, &tv.certificate) {
                    Some(secret) => {
                        tv.ask = Some(ask);
                        tv.stage = Stage::Pairing { shown: true, until_ms: now_ms + PAIRING_MS };
                        out.push(Output::Send(line(peer, PAIRING_PORT), secret));
                    }
                    // Le code reste à l'écran : la personne peut le relire.
                    None => out.push(Output::Answer(ask, Err(RequestError::InvalidCode))),
                }
            }
            (Stage::Unpaired | Stage::Pairing { .. }, code) => {
                if code.is_some() {
                    // Ce code n'est plus valable : le téléviseur en montre un autre.
                    out.push(Output::Answer(ask, Err(RequestError::InvalidCode)));
                } else {
                    tv.ask = Some(ask);
                }
                out.push(tv.pair(peer, now_ms));
                out.push(self.network());
            }
            _ => out.push(Output::Answer(ask, Err(RequestError::Refused))),
        }
        out
    }
}

impl local::Controller for Controller {
    fn peers(&mut self, peers: Vec<Peer>, now_ms: u64) -> Vec<Output> {
        let before = self.trusted.len();
        let kept = |id: &String| peers.iter().any(|peer| peer.id == *id);
        self.televisions.retain(|id, _| kept(id));
        self.trusted.retain(|id, _| kept(id));
        let mut changed = self.trusted.len() != before;
        let mut opening = Vec::new();
        for Peer { id, name } in peers {
            if !self.televisions.contains_key(&id) {
                let mut tv = Television::default();
                match self.trusted.get(&id) {
                    Some(Some(_)) => {
                        tv.stage = Stage::Opening;
                        opening.push(Output::Open(line(&id, REMOTE_PORT)));
                    }
                    // Un code ne s'affiche pas à chaque redémarrage de la maison.
                    Some(None) => {}
                    None => {
                        self.trusted.insert(id.clone(), None);
                        changed = true;
                        opening.push(tv.pair(&id, now_ms));
                    }
                }
                self.televisions.insert(id.clone(), tv);
            }
            if let Some(tv) = self.televisions.get_mut(&id) {
                tv.name = name;
            }
        }
        let mut out = vec![Output::Online(true)];
        out.extend(changed.then_some(Output::Save));
        out.extend(self.announce());
        out.extend(self.show());
        out.extend(opening);
        out
    }

    fn opened(&mut self, line: &Line, certificate: &[u8], now_ms: u64) -> Vec<Output> {
        let peer = line.peer.as_str();
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        tv.reader = Reader::default();
        tv.heard_ms = Some(now_ms);
        tv.certificate = certificate.to_vec();
        let close = Output::Close(line.clone());
        match (line.port, tv.stage) {
            (PAIRING_PORT, Stage::Pairing { .. }) => vec![Output::Send(line.clone(), pairing::hello())],
            // Le téléviseur est là, mais refuse la télécommande : il l'a oubliée.
            (PAIRING_PORT, Stage::Probing) => {
                let warning = format!("{} : le téléviseur ne reconnaît plus Genkano, un code est nécessaire", tv.name);
                tv.silent = false;
                let mut out = vec![close, Output::Warning(warning)];
                out.extend(self.unpair(peer, RequestError::Refused));
                out
            }
            (REMOTE_PORT, Stage::Opening) => {
                let expected = self.trusted.get(peer).cloned().flatten().unwrap_or_default();
                if certificate.is_empty() || (!expected.is_empty() && expected != fingerprint(certificate)) {
                    let warning = format!("{} : un autre appareil répond, un code est nécessaire", tv.name);
                    let mut out = vec![close, Output::Warning(warning)];
                    out.extend(self.unpair(peer, RequestError::Refused));
                    return out;
                }
                tv.stage = Stage::Open { known: false };
                tv.features = 0;
                Vec::new()
            }
            _ => vec![close],
        }
    }

    fn closed(&mut self, line: &Line, now_ms: u64) -> Vec<Output> {
        let peer = line.peer.as_str();
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        match (line.port, tv.stage) {
            (PAIRING_PORT, Stage::Pairing { shown, .. }) => {
                tv.silent = !shown;
                self.unpair(peer, RequestError::Offline)
            }
            (PAIRING_PORT, Stage::Probing) => {
                tv.stage = Stage::Waiting { until_ms: tv.retry.next(now_ms) };
                Vec::new()
            }
            (REMOTE_PORT, Stage::Opening | Stage::Open { .. }) => self.lose(peer, now_ms),
            _ => Vec::new(),
        }
    }

    fn received(&mut self, line: &Line, data: &[u8], now_ms: u64) -> Vec<Output> {
        let peer = line.peer.as_str();
        let Some(tv) = self.televisions.get_mut(peer) else { return Vec::new() };
        tv.heard_ms = Some(now_ms);
        let pairing = match (line.port, tv.stage) {
            (PAIRING_PORT, Stage::Pairing { .. }) => true,
            (REMOTE_PORT, Stage::Open { .. }) => false,
            _ => return Vec::new(),
        };
        let Ok(messages) = tv.reader.read(data) else {
            let warning = format!("{} : ce qui répond n'est pas un téléviseur Android TV", tv.name);
            let mut out = vec![Output::Close(line.clone()), Output::Warning(warning)];
            out.extend(if pairing { self.unpair(peer, RequestError::Refused) } else { self.lose(peer, now_ms) });
            return out;
        };
        let mut out = Vec::new();
        for message in messages {
            out.extend(if pairing {
                self.pairing(peer, &message, now_ms)
            } else {
                self.remote(peer, &message, now_ms)
            });
        }
        out
    }

    fn command(&mut self, order: u64, device: &DeviceId, command: Command, now_ms: u64) -> Vec<Output> {
        let failed = |reason: &str| vec![Output::Failed(order, reason.into())];
        let peer = device.as_str();
        let Some(tv) = self.televisions.get_mut(peer) else { return failed("le téléviseur est inconnu") };
        if tv.stage != (Stage::Open { known: true }) {
            return failed("le téléviseur n'est pas joignable, il est peut-être éteint");
        }
        match command {
            Command::SetPower(on) => {
                let sent = Output::Sent(order, State::Power(on));
                // La touche inverse l'état : elle ne part que s'il doit changer.
                let then = if tv.on == Some(on) {
                    Output::State(device.clone(), State::Power(on))
                } else {
                    Output::Send(line(peer, REMOTE_PORT), remote::press(Key::Power))
                };
                vec![sent, then]
            }
            Command::SetVolume(wanted) => {
                let Some(volume) = tv.volume.filter(|volume| volume.max > 0) else {
                    return failed("ce téléviseur ne dit pas son volume");
                };
                let crans = (u64::from(wanted.get()) * u64::from(volume.max) + 50) / 100;
                let level = u32::try_from(crans).unwrap_or(volume.max).max(u32::from(wanted.get() > 0));
                let goal = Volume { level, max: volume.max, muted: false };
                let Some(expected) = goal.percent() else { return failed("ce volume est impossible") };
                let mut out = vec![Output::Sent(order, State::Volume(expected))];
                if volume.percent() == Some(expected) {
                    tv.target = None;
                    out.push(Output::State(device.clone(), State::Volume(expected)));
                    return out;
                }
                tv.target = Some(Target { level, owed: 0, until_ms: 0, tries: 0 });
                out.extend(tv.approach(peer, now_ms));
                out
            }
            _ => failed("le téléviseur ne sait pas exécuter la commande"),
        }
    }

    fn request(&mut self, ask: u64, request: Request, now_ms: u64) -> Vec<Output> {
        match request {
            Request::Pair { address, code } => self.pair(ask, &address, code, now_ms),
            _ => vec![Output::Answer(ask, Err(RequestError::Refused))],
        }
    }

    fn tapped(&mut self, card: &str, button: &str) -> Vec<Output> {
        let key = match button {
            "home" => Key::Home,
            "back" => Key::Back,
            "play" => Key::PlayPause,
            _ => return Vec::new(),
        };
        let open = self.televisions.get(card).is_some_and(|tv| tv.stage == Stage::Open { known: true });
        if open { vec![Output::Send(line(card, REMOTE_PORT), remote::press(key))] } else { Vec::new() }
    }

    fn timer(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = Vec::new();
        let peers: Vec<_> = self.televisions.keys().cloned().collect();
        for peer in peers {
            let Some(tv) = self.televisions.get_mut(&peer) else { continue };
            match tv.stage {
                Stage::Waiting { until_ms } if until_ms <= now_ms => {
                    tv.stage = Stage::Opening;
                    out.push(Output::Open(line(&peer, REMOTE_PORT)));
                }
                Stage::Pairing { until_ms, .. } if until_ms <= now_ms => {
                    out.push(Output::Close(line(&peer, PAIRING_PORT)));
                    out.extend(self.unpair(&peer, RequestError::NoAnswer));
                }
                Stage::Open { .. } if tv.quiet_ms() <= now_ms => {
                    out.push(Output::Close(line(&peer, REMOTE_PORT)));
                    out.extend(self.lose(&peer, now_ms));
                }
                Stage::Open { .. } => {
                    let Some(target) = tv.target.as_mut().filter(|target| target.until_ms <= now_ms) else { continue };
                    target.tries += 1;
                    if target.tries < VOLUME_TRIES {
                        out.extend(tv.approach(&peer, now_ms));
                    } else {
                        // La commande échouera d'elle-même, faute de confirmation.
                        tv.target = None;
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn wake_ms(&self) -> Option<u64> {
        let at = |tv: &Television| match tv.stage {
            Stage::Unpaired | Stage::Probing | Stage::Opening => None,
            Stage::Waiting { until_ms } | Stage::Pairing { until_ms, .. } => Some(until_ms),
            Stage::Open { .. } => {
                Some(tv.target.as_ref().map_or(u64::MAX, |target| target.until_ms).min(tv.quiet_ms()))
            }
        };
        self.televisions.values().filter_map(at).min()
    }

    fn saved(&self) -> Vec<u8> {
        serde_json::to_vec(&self.trusted).unwrap_or_default()
    }
}

impl Television {
    /// Le moment où son silence voudra dire qu'il est parti.
    fn quiet_ms(&self) -> u64 {
        self.heard_ms.unwrap_or_default().saturating_add(SILENCE_MS)
    }
}

#[cfg(test)]
mod tests {
    use genkano_link::local::Controller as _;
    use genkano_link::wire::{Writer, fields};

    use super::*;
    use crate::certificate::tests::{CLIENT, TELEVISION};
    use crate::frame::written;

    const ID: &str = "4";
    /// Les deux premiers chiffres sont ceux que ces certificats donnent.
    const CODE: &str = "294af1";

    fn pairing() -> Line {
        line(ID, PAIRING_PORT)
    }

    fn remote() -> Line {
        line(ID, REMOTE_PORT)
    }

    fn told(field: u32, content: &[u8]) -> Vec<u8> {
        written(&Writer::default().number(1, 2_u32).number(2, 200_u32).bytes(field, content).done())
    }

    fn says(field: u32, content: Writer) -> Vec<u8> {
        written(&Writer::default().bytes(field, &content.done()).done())
    }

    fn volume(level: u32, muted: bool) -> Vec<u8> {
        says(50, Writer::default().number(6, 20_u32).number(7, level).number(8, muted))
    }

    /// Les touches envoyées, et les champs des autres messages.
    fn sent(outputs: &[Output]) -> Vec<u64> {
        let mut all = Vec::new();
        for output in outputs {
            let Output::Send(_, bytes) = output else { continue };
            let message = Reader::default().read(bytes).unwrap().pop().unwrap();
            let (kind, value) = *fields(&message).unwrap().last().unwrap();
            all.push(if kind == 10 { fields(value.bytes()).unwrap()[0].1.number() } else { 1000 + u64::from(kind) });
        }
        all
    }

    fn states(outputs: &[Output]) -> Vec<State> {
        let state = |output: &Output| if let Output::State(_, state) = output { Some(*state) } else { None };
        outputs.iter().filter_map(state).collect()
    }

    fn progress(outputs: &[Output]) -> Option<Progress> {
        outputs.iter().rev().find_map(|output| match output {
            Output::Network(network) => network.nodes.first().map(|node| node.progress),
            _ => None,
        })
    }

    fn added(saved: &[u8]) -> (Controller, Vec<Output>) {
        let mut tv = Controller::new(saved, CLIENT.to_vec());
        let out = tv.peers(vec![Peer { id: ID.into(), name: "Salon".into() }], 0);
        (tv, out)
    }

    /// Jusqu'au code à l'écran.
    fn shown() -> Controller {
        let (mut tv, out) = added(b"");
        assert_eq!(out.last(), Some(&Output::Open(pairing())));
        assert_eq!(progress(&out), Some(Progress::Joining));
        assert!(out.contains(&Output::Save) && out.contains(&Output::Devices(Vec::new())));
        assert_eq!(sent(&tv.opened(&pairing(), TELEVISION, 10)).len(), 1);
        assert_eq!(sent(&tv.received(&pairing(), &told(11, &[]), 20)), [1020]);
        assert_eq!(sent(&tv.received(&pairing(), &told(20, &[]), 30)), [1030]);
        assert_eq!(progress(&tv.received(&pairing(), &told(31, &[]), 40)), Some(Progress::NeedsCode));
        tv
    }

    fn give(tv: &mut Controller, ask: u64, code: Option<&str>) -> Vec<Output> {
        let code = code.map(|code| ShownCode::new(code).unwrap());
        tv.request(ask, Request::Pair { address: ID.into(), code }, 50)
    }

    /// Jusqu'à la télécommande reliée, le volume à 10 crans sur 20.
    fn joined() -> Controller {
        let mut tv = shown();
        assert_eq!(sent(&give(&mut tv, 7, Some(CODE))), [1040]);
        let out = tv.received(&pairing(), &told(41, &[]), 60);
        assert_eq!(out[0], Output::Close(pairing()));
        assert!(out.contains(&Output::Open(remote())) && out.contains(&Output::Answer(7, Ok(()))));
        assert_eq!(progress(&out), Some(Progress::Ready));
        assert!(out.iter().any(|output| matches!(output, Output::Devices(devices) if devices.len() == 1)));
        assert_eq!(tv.opened(&remote(), TELEVISION, 70), []);
        let info = Writer::default().text(1, "BRAVIA 4K").text(2, "Sony").done();
        let hello = says(1, Writer::default().number(1, 0xffff_u32).bytes(2, &info));
        let out = tv.received(&remote(), &hello, 80);
        assert_eq!(sent(&out), [1001]);
        assert!(matches!(&out[1], Output::Network(n) if n.nodes[0].product.as_deref() == Some("Sony BRAVIA 4K")));
        assert_eq!(sent(&tv.received(&remote(), &says(2, Writer::default().number(1, 1_u32)), 90)), [1002]);
        let out = tv.received(&remote(), &says(40, Writer::default().number(1, 1_u32)), 100);
        assert!(out.contains(&Output::Save) && out.contains(&Output::Available(device(ID).unwrap(), true)));
        assert_eq!(states(&out), [State::Power(true)]);
        assert!(matches!(out.last(), Some(Output::Cards(cards)) if cards.len() == 1));
        assert_eq!(
            states(&tv.received(&remote(), &volume(10, false), 110)),
            [State::Volume(Percent::new(50).unwrap())]
        );
        tv
    }

    #[test]
    fn a_code_joins_a_television_for_good() {
        let mut tv = joined();
        // La même maison, redémarrée : aucun code, et le même téléviseur attendu.
        let (mut again, out) = added(&tv.saved());
        assert_eq!(out.last(), Some(&Output::Open(remote())));
        assert_eq!(again.opened(&remote(), TELEVISION, 0), []);
        // Un autre appareil à la même adresse demande un nouveau code.
        let (mut again, _) = added(&tv.saved());
        let out = again.opened(&remote(), CLIENT, 0);
        assert_eq!((&out[0], progress(&out)), (&Output::Close(remote()), Some(Progress::NeedsCode)));
        // Retiré, il est oublié.
        assert!(tv.peers(Vec::new(), 0).contains(&Output::Save));
        assert_eq!(tv.saved(), b"{}");
    }

    #[test]
    fn a_wrong_code_can_be_corrected() {
        let mut tv = shown();
        assert_eq!(give(&mut tv, 7, Some("004af1")), [Output::Answer(7, Err(RequestError::InvalidCode))]);
        // Le téléviseur a le dernier mot, et affiche un autre code.
        give(&mut tv, 8, Some(CODE));
        let refused = written(&Writer::default().number(1, 2_u32).number(2, 402_u32).done());
        let out = tv.received(&pairing(), &refused, 60);
        assert_eq!(out, [Output::Answer(8, Err(RequestError::InvalidCode)), Output::Open(pairing())]);
        // Il s'éteint : la demande reçoit sa réponse, et un nouvel essai reste possible.
        let out = give(&mut tv, 9, None);
        assert!(out.contains(&Output::Open(pairing())));
        let out = tv.closed(&pairing(), 70);
        assert_eq!(out[0], Output::Answer(9, Err(RequestError::Offline)));
        assert_eq!((progress(&out), tv.wake_ms()), (Some(Progress::NeedsCode), None));
        // Un redémarrage n'affiche pas de code sans qu'on le demande.
        let (_, out) = added(&tv.saved());
        assert!(!out.iter().any(|output| matches!(output, Output::Open(_))));
        let ask = Request::Pair { address: "5".into(), code: None };
        assert_eq!(tv.request(1, ask, 0), [Output::Answer(1, Err(RequestError::UnknownNode))]);
    }

    #[test]
    fn a_slow_television_does_not_block() {
        let mut tv = shown();
        give(&mut tv, 7, Some(CODE));
        let out = tv.timer(tv.wake_ms().unwrap());
        assert_eq!(out[..2], [Output::Close(pairing()), Output::Answer(7, Err(RequestError::NoAnswer))]);
        let mut tv = shown();
        let out = tv.received(&pairing(), &told(99, &[]), 60);
        assert_eq!((&out[0], progress(&out)), (&Output::Close(pairing()), Some(Progress::NeedsCode)));
        // Une page web répond sur ce port.
        let mut tv = shown();
        assert_eq!(tv.received(&pairing(), &[0xff; 20], 60)[0], Output::Close(pairing()));
    }

    #[test]
    fn power_is_a_toggle() {
        let mut tv = joined();
        let id = device(ID).unwrap();
        let out = tv.command(1, &id, Command::SetPower(true), 200);
        assert_eq!(out, [Output::Sent(1, State::Power(true)), Output::State(id.clone(), State::Power(true))]);
        assert_eq!(sent(&tv.command(2, &id, Command::SetPower(false), 200)), [26]);
        let out = tv.received(&remote(), &says(40, Writer::default()), 210);
        assert_eq!(states(&out), [State::Power(false)]);
        assert_eq!(out.last(), Some(&Output::Cards(Vec::new())));
        assert_eq!(sent(&tv.tapped(ID, "home")), [3]);
        assert!(tv.tapped(ID, "autre").is_empty());
        assert!(matches!(tv.command(3, &id, Command::SetLock(true), 0)[..], [Output::Failed(3, _)]));
    }

    #[test]
    fn the_volume_is_reached_step_by_step() {
        // Un téléviseur avance d'un ou de deux crans par appui.
        for (step, wanted) in [(1, 90), (2, 90), (1, 0), (1, 51), (2, 3)] {
            let mut tv = joined();
            let id = device(ID).unwrap();
            let mut out = tv.command(1, &id, Command::SetVolume(Percent::new(wanted).unwrap()), 200);
            let Output::Sent(1, State::Volume(expected)) = out[0] else { panic!("{out:?}") };
            let mut level: u32 = 10;
            for _ in 0..30 {
                let mut next = Vec::new();
                for key in sent(&out) {
                    level = if key == 24 { (level + step).min(20) } else { level.saturating_sub(step) };
                    next.extend(tv.received(&remote(), &volume(level, false), 210));
                }
                out = next;
            }
            let reached = Volume { level, max: 20, muted: false }.percent().unwrap();
            assert!(reached.get().abs_diff(expected.get()) <= 5 * (step as u8 - 1), "{step} {wanted} {level}");
        }
    }

    #[test]
    fn a_muted_television_speaks_again() {
        let mut tv = joined();
        let id = device(ID).unwrap();
        assert_eq!(states(&tv.received(&remote(), &volume(10, true), 200)), [State::Volume(Percent::new(0).unwrap())]);
        assert_eq!(sent(&tv.command(1, &id, Command::SetVolume(Percent::new(60).unwrap()), 200)), [164]);
        assert_eq!(sent(&tv.received(&remote(), &volume(10, false), 210)), [24]);
        // Sans réponse, quelques essais suffisent.
        assert_eq!(sent(&tv.timer(210 + VOLUME_MS)), [24]);
        assert_eq!(sent(&tv.timer(210 + 2 * VOLUME_MS)), [24]);
        assert!(tv.timer(210 + 3 * VOLUME_MS).is_empty());
        assert_eq!(tv.wake_ms(), Some(210 + SILENCE_MS));
    }

    #[test]
    fn a_lost_television_is_tried_again() {
        let mut tv = joined();
        let ping = says(8, Writer::default().number(1, 5_u32));
        assert_eq!(sent(&tv.received(&remote(), &ping, 1_000)), [1009]);
        let out = tv.timer(tv.wake_ms().unwrap());
        assert_eq!(out[0], Output::Close(remote()));
        assert!(out.contains(&Output::Available(device(ID).unwrap(), false)));
        let failed = tv.command(1, &device(ID).unwrap(), Command::SetPower(true), 0);
        assert!(matches!(failed[..], [Output::Failed(1, _)]));

        // Il est éteint : personne ne répond, il reste relié.
        let mut now_ms = tv.wake_ms().unwrap();
        assert_eq!(tv.timer(now_ms), [Output::Open(remote())]);
        tv.closed(&remote(), now_ms);
        now_ms = tv.wake_ms().unwrap();
        tv.timer(now_ms);
        assert!(tv.closed(&remote(), now_ms).contains(&Output::Open(pairing())));
        assert!(tv.closed(&pairing(), now_ms).is_empty());

        // Il est là, mais refuse la télécommande : il l'a oubliée.
        for _ in 0..3 {
            now_ms = tv.wake_ms().unwrap();
            assert_eq!(tv.timer(now_ms), [Output::Open(remote())]);
            tv.opened(&remote(), TELEVISION, now_ms);
            tv.closed(&remote(), now_ms);
        }
        let out = tv.opened(&pairing(), TELEVISION, now_ms);
        assert_eq!((&out[0], progress(&out)), (&Output::Close(pairing()), Some(Progress::NeedsCode)));
        assert!(out.contains(&Output::Devices(Vec::new())));
    }
}
