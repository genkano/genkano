//! Le relais Bluetooth d'un appareil ESPHome (`bluetooth_proxy`) : il répète ce qu'il
//! entend autour de lui, et joint un appareil à la place de Genkano.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use thiserror::Error;

use crate::session::Message;
use crate::wire::{Value, Writer, fields};

const LISTEN: u32 = 66;
const DEVICE: u32 = 68;
const LINKED: u32 = 69;
const LIST: u32 = 70;
const LISTED: u32 = 71;
const LIST_DONE: u32 = 72;
const READ: u32 = 73;
const READ_DONE: u32 = 74;
const WRITE: u32 = 75;
const REFUSED: u32 = 82;
const WRITE_DONE: u32 = 83;
const HEARD: u32 = 93;

/// Les annonces telles qu'elles sont reçues, plusieurs à la fois.
const RAW: u32 = 1;
const DISCONNECT: u32 = 1;
/// Sans la liste de services gardée par le relais : elle peut être vieille.
const CONNECT: u32 = 5;
/// La valeur s'écrit, et l'appareil confirme.
const CONFIRMED_WRITE: u64 = 0x08;

/// L'adresse d'un appareil Bluetooth, comme `c0:ff:ee:00:11:22`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BluetoothAddress(u64);

/// Ce texte n'est pas une adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("une adresse Bluetooth s'écrit comme « c0:ff:ee:00:11:22 »")]
pub struct InvalidAddress;

impl FromStr for BluetoothAddress {
    type Err = InvalidAddress;

    fn from_str(written: &str) -> Result<Self, InvalidAddress> {
        let pairs: Vec<_> = written.trim().split(':').collect();
        let is_pair = |pair: &&str| pair.len() == 2 && pair.bytes().all(|byte| byte.is_ascii_hexdigit());
        if pairs.len() != 6 || !pairs.iter().all(is_pair) {
            return Err(InvalidAddress);
        }
        u64::from_str_radix(&pairs.concat(), 16).map(Self).map_err(|_| InvalidAddress)
    }
}

impl From<u32> for BluetoothAddress {
    fn from(address: u32) -> Self {
        Self(address.into())
    }
}

impl fmt::Display for BluetoothAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [_, _, pairs @ ..] = self.0.to_be_bytes();
        let pairs: Vec<_> = pairs.iter().map(|pair| format!("{pair:02x}")).collect();
        f.write_str(&pairs.join(":"))
    }
}

/// Ce qu'un appareil dit à tout le voisinage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advert {
    /// Qui parle.
    pub address: BluetoothAddress,
    /// Son genre d'adresse, à répéter pour le joindre.
    pub kind: u32,
    /// La force du signal, en dBm : plus proche de zéro, plus fort.
    pub strength: i32,
    /// Le nom qu'il se donne.
    pub name: Option<String>,
    /// Ce qu'il dit sous le numéro de chaque fabricant.
    pub makers: Vec<(u16, Vec<u8>)>,
}

/// Une valeur d'un appareil joint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Characteristic {
    handle: u32,
    confirms: bool,
}

impl Characteristic {
    /// L'appareil confirme chaque écriture.
    pub fn confirms(self) -> bool {
        self.confirms
    }
}

/// Les valeurs d'un appareil, par identifiant complet.
pub type Characteristics = BTreeMap<String, Characteristic>;

/// Ce que dit un relais.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relayed {
    /// Ce qu'il entend autour de lui.
    Heard(Vec<Advert>),
    /// Il a joint un appareil, ou l'a perdu.
    Linked(BluetoothAddress, bool),
    /// Une partie des valeurs de l'appareil.
    Listed(BluetoothAddress, Characteristics),
    /// Toutes ont été dites.
    ListDone(BluetoothAddress),
    /// Une valeur lue.
    Read(BluetoothAddress, Vec<u8>),
    /// L'écriture est confirmée.
    Written(BluetoothAddress),
    /// La lecture ou l'écriture a échoué.
    Refused(BluetoothAddress),
}

/// Demande à entendre tout ce qui s'annonce.
pub fn listen() -> Message {
    (LISTEN, Writer::default().number(1, RAW).done())
}

/// Joint un appareil entendu.
pub fn connect(address: BluetoothAddress, kind: u32) -> Message {
    let message = Writer::default().number(1, address.0).number(2, CONNECT).number(3, true).number(4, kind);
    (DEVICE, message.done())
}

/// Le quitte.
pub fn disconnect(address: BluetoothAddress) -> Message {
    (DEVICE, Writer::default().number(1, address.0).number(2, DISCONNECT).done())
}

/// Demande ses valeurs.
pub fn list(address: BluetoothAddress) -> Message {
    (LIST, Writer::default().number(1, address.0).done())
}

/// Lit une valeur.
pub fn read(address: BluetoothAddress, Characteristic { handle, .. }: Characteristic) -> Message {
    (READ, Writer::default().number(1, address.0).number(2, handle).done())
}

/// Écrit une valeur.
pub fn write(address: BluetoothAddress, one: Characteristic, data: &[u8]) -> Message {
    let message = Writer::default().number(1, address.0).number(2, one.handle).number(3, one.confirms);
    (WRITE, message.bytes(4, data).done())
}

/// Lit un message d'un relais. `None` s'il parle d'autre chose, ou s'il est abîmé.
pub fn relayed(kind: u32, payload: &[u8]) -> Option<Relayed> {
    if !(LISTEN..=HEARD).contains(&kind) {
        return None;
    }
    let fields = fields(payload)?;
    if kind == HEARD {
        return Some(Relayed::Heard(all(&fields, 1).filter_map(|advert| heard(advert.bytes())).collect()));
    }
    let address = BluetoothAddress(one(&fields, 1).number());
    Some(match kind {
        LINKED => Relayed::Linked(address, one(&fields, 2).is_true()),
        LISTED => Relayed::Listed(address, all(&fields, 2).flat_map(|service| values(service.bytes())).collect()),
        LIST_DONE => Relayed::ListDone(address),
        READ_DONE => Relayed::Read(address, one(&fields, 3).bytes().to_vec()),
        WRITE_DONE => Relayed::Written(address),
        REFUSED => Relayed::Refused(address),
        _ => return None,
    })
}

type Fields<'a> = [(u32, Value<'a>)];

fn one<'a>(fields: &Fields<'a>, wanted: u32) -> Value<'a> {
    all(fields, wanted).next().unwrap_or(Value::Number(0))
}

fn all<'a>(fields: &Fields<'a>, wanted: u32) -> impl Iterator<Item = Value<'a>> {
    fields.iter().filter(move |(field, _)| *field == wanted).map(|(_, value)| *value)
}

fn heard(advert: &[u8]) -> Option<Advert> {
    let fields = fields(advert)?;
    let zigzag = one(&fields, 2).number();
    let strength = i32::try_from(zigzag >> 1).ok()?;
    let (name, makers) = announced(one(&fields, 4).bytes());
    Some(Advert {
        address: BluetoothAddress(one(&fields, 1).number()),
        kind: u32::try_from(one(&fields, 3).number()).ok()?,
        strength: if zigzag & 1 == 1 { -strength - 1 } else { strength },
        name,
        makers,
    })
}

/// Le nom et les données de fabricant d'une annonce : des morceaux précédés de leur
/// longueur et de leur genre.
fn announced(mut data: &[u8]) -> (Option<String>, Vec<(u16, Vec<u8>)>) {
    const SHORT_NAME: u8 = 0x08;
    const NAME: u8 = 0x09;
    const MAKER: u8 = 0xff;
    let (mut name, mut makers) = (None, Vec::new());
    while let Some((length, rest)) = data.split_first() {
        let Some((piece, after)) = rest.split_at_checked(usize::from(*length)) else { break };
        match piece {
            [NAME, text @ ..] => name = Some(String::from_utf8_lossy(text).into_owned()),
            [SHORT_NAME, text @ ..] => name = name.or_else(|| Some(String::from_utf8_lossy(text).into_owned())),
            [MAKER, low, high, said @ ..] => makers.push((u16::from_le_bytes([*low, *high]), said.to_vec())),
            _ => {}
        }
        data = after;
    }
    (name.filter(|name| !name.is_empty()), makers)
}

fn values(service: &[u8]) -> Vec<(String, Characteristic)> {
    let value = |written: &[u8]| {
        let fields = fields(written)?;
        let handle = u32::try_from(one(&fields, 2).number()).ok()?;
        let confirms = one(&fields, 3).number() & CONFIRMED_WRITE != 0;
        Some((uuid(&fields, 5)?, Characteristic { handle, confirms }))
    };
    let Some(fields) = fields(service) else { return Vec::new() };
    all(&fields, 3).filter_map(|one| value(one.bytes())).collect()
}

/// L'identifiant complet, écrit en deux moitiés ou en court.
fn uuid(fields: &Fields<'_>, short: u32) -> Option<String> {
    /// La fin commune à tous les identifiants courts.
    const BASE: u128 = 0x0000_0000_0000_1000_8000_0080_5f9b_34fb;
    let mut halves = Vec::new();
    for half in all(fields, 1) {
        match half {
            Value::Number(number) => halves.push(number),
            Value::Bytes(mut packed) => {
                while !packed.is_empty() {
                    let (number, rest) = crate::wire::varint(packed)?;
                    halves.push(number);
                    packed = rest;
                }
            }
            Value::Fixed(_) => return None,
        }
    }
    let whole = match *halves {
        [high, low] => u128::from(high) << 64 | u128::from(low),
        [] => u128::from(one(fields, short).number()) << 96 | BASE,
        _ => return None,
    };
    let text = format!("{whole:032x}");
    Some([&text[..8], &text[8..12], &text[12..16], &text[16..20], &text[20..]].join("-"))
}

/// Ce que dit un relais, pour un relais simulé.
#[cfg(any(test, feature = "simulated"))]
pub mod simulated {
    use super::*;

    /// Une demande faite à un relais.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Asked {
        /// Entendre les annonces.
        Listen,
        /// Joindre, ou quitter.
        Link(u64, bool),
        /// Dire ses valeurs.
        List(u64),
        /// Lire la valeur de ce numéro.
        Read(u64, u64),
        /// Écrire la valeur de ce numéro.
        Write(u64, u64, Vec<u8>),
    }

    /// Lit une demande.
    pub fn asked(kind: u32, payload: &[u8]) -> Option<Asked> {
        let fields = fields(payload)?;
        let (address, second) = (one(&fields, 1).number(), one(&fields, 2).number());
        Some(match kind {
            LISTEN => Asked::Listen,
            DEVICE => Asked::Link(address, second != u64::from(DISCONNECT)),
            LIST => Asked::List(address),
            READ => Asked::Read(address, second),
            WRITE => Asked::Write(address, second, one(&fields, 4).bytes().to_vec()),
            _ => return None,
        })
    }

    /// L'annonce d'un appareil.
    pub fn advert(address: u64, strength: i32, name: &str, company: u16, said: &[u8]) -> Message {
        let piece = |kind: u8, content: &[u8]| [&[content.len() as u8 + 1, kind], content].concat();
        let data = [piece(0x09, name.as_bytes()), piece(0xff, &[&company.to_le_bytes(), said].concat())].concat();
        let zigzag = (strength << 1 ^ strength >> 31) as u32;
        let advert = Writer::default().number(1, address).number(2, zigzag).number(3, 1_u32).bytes(4, &data);
        (HEARD, Writer::default().bytes(1, &advert.done()).done())
    }

    /// L'appareil est joint, ou perdu.
    pub fn linked(address: u64, linked: bool) -> Message {
        (LINKED, Writer::default().number(1, address).number(2, linked).number(3, 247_u32).done())
    }

    /// Ses valeurs, avec le numéro de chacune, puis la fin de la liste.
    pub fn listed(address: u64, all: &[(String, u32)]) -> [Message; 2] {
        let service = all.iter().fold(Writer::default().number(2, 1_u32), |service, (uuid, handle)| {
            let whole = u128::from_str_radix(&uuid.replace('-', ""), 16).unwrap_or_default();
            let (high, low) = ((whole >> 64) as u64, whole as u64);
            let value = Writer::default().required(1, high).required(1, low).number(2, *handle).number(3, 0x0a_u32);
            service.bytes(3, &value.done())
        });
        let list = Writer::default().number(1, address).bytes(2, &service.done());
        [(LISTED, list.done()), (LIST_DONE, Writer::default().number(1, address).done())]
    }

    /// La réponse à une lecture, à une écriture, ou un refus.
    pub fn answer(address: u64, handle: u64, answer: Result<Option<&[u8]>, ()>) -> Message {
        let message = Writer::default().number(1, address).number(2, handle);
        match answer {
            Ok(Some(data)) => (READ_DONE, message.bytes(3, data).done()),
            Ok(None) => (WRITE_DONE, message.done()),
            Err(()) => (REFUSED, message.number(3, 133_u32).done()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "c0:ff:ee:00:11:22";

    fn address() -> BluetoothAddress {
        ADDRESS.parse().unwrap()
    }

    #[test]
    fn an_address_is_written_one_way() {
        assert_eq!("C0:FF:EE:00:11:22".parse::<BluetoothAddress>().unwrap().to_string(), ADDRESS);
        assert_eq!("00:00:00:00:00:01".parse::<BluetoothAddress>().unwrap().to_string(), "00:00:00:00:00:01");
        for wrong in ["", "c0ffee001122", "c0:ff:ee:00:11", "c0:ff:ee:00:11:2g", "+0:ff:ee:00:11:22"] {
            assert!(wrong.parse::<BluetoothAddress>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn what_is_heard_has_a_name_and_a_maker() {
        let (kind, payload) = simulated::advert(address().0, -71, "TT214H BlueFrog", 171, &[0x2a, 1]);
        let Some(Relayed::Heard(all)) = relayed(kind, &payload) else { panic!() };
        let advert = Advert {
            address: address(),
            kind: 1,
            strength: -71,
            name: Some("TT214H BlueFrog".into()),
            makers: vec![(171, vec![0x2a, 1])],
        };
        assert_eq!(all, [advert]);
        // Un morceau coupé ne cache pas les précédents.
        assert_eq!(announced(&[2, 9, b'a', 9, 0xff, 1]), (Some("a".into()), Vec::new()));
        assert_eq!(announced(&[0, 0, 2, 9, b'a']), (Some("a".into()), Vec::new()));
    }

    #[test]
    fn values_are_found_by_their_whole_name() {
        let long = "5a401524-ab2e-2548-c435-08c300000710".to_owned();
        let [(kind, payload), (done, end)] = simulated::listed(address().0, &[(long.clone(), 12)]);
        let Some(Relayed::Listed(_, values)) = relayed(kind, &payload) else { panic!() };
        assert_eq!(values[&long], Characteristic { handle: 12, confirms: true });
        assert_eq!(relayed(done, &end), Some(Relayed::ListDone(address())));

        let short = Writer::default().number(2, 3_u32).number(3, 2_u32).number(5, 0x2a00_u32).done();
        let values = super::values(&Writer::default().bytes(3, &short).done());
        assert_eq!(
            values,
            [("00002a00-0000-1000-8000-00805f9b34fb".into(), Characteristic { handle: 3, confirms: false })]
        );
    }

    #[test]
    fn a_request_says_what_it_must() {
        use simulated::{Asked, asked};
        let read = |(kind, payload): Message| asked(kind, &payload);
        let (at, one) = (address().0, Characteristic { handle: 9, confirms: true });
        assert_eq!(read(listen()), Some(Asked::Listen));
        assert_eq!(read(connect(address(), 1)), Some(Asked::Link(at, true)));
        assert_eq!(read(disconnect(address())), Some(Asked::Link(at, false)));
        assert_eq!(read(list(address())), Some(Asked::List(at)));
        assert_eq!(read(super::read(address(), one)), Some(Asked::Read(at, 9)));
        assert_eq!(read(write(address(), one, &[1, 2])), Some(Asked::Write(at, 9, vec![1, 2])));
        let (kind, payload) = simulated::answer(at, 9, Ok(Some(&[7])));
        assert_eq!(relayed(kind, &payload), Some(Relayed::Read(address(), vec![7])));
        let (kind, payload) = simulated::answer(at, 9, Err(()));
        assert_eq!(relayed(kind, &payload), Some(Relayed::Refused(address())));
        assert_eq!(relayed(LINKED, &[0xff]), None);
        assert_eq!(relayed(7, &[]), None);
    }
}
