//! Les pièces d'un aspirateur et l'endroit où il se trouve.
//!
//! D'après les fichiers `.proto` de `homebridge-eufy-robovac-matter` et les canaux relevés
//! par `eufy-sdk`. Les distances sont en centimètres.

use genkano_link::wire::{Value as Field, Writer, fields, varint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::robot::{message, number, written};

/// Les pièces de la carte en service, par la même voie que l'état.
pub(crate) const ROOMS: &str = "165";

/// Le type d'un message qui porte un morceau de carte.
const MAP_DATA: u64 = 41;
/// Ce que porte un morceau de carte.
mod channel {
    pub(super) const OUTLINE: u64 = 4;
    pub(super) const ROOMS: u64 = 5;
    pub(super) const POSITION: u64 = 7;
}

/// Genkano montre 40 réglages par appareil, dont quatre qui ne sont pas des pièces.
const MAX_ROOMS: usize = 36;
const MAX_NAME: usize = 50;
/// Une carte de 100 m de côté, à 5 cm par case.
const MAX_CELLS: usize = 4_000_000;

/// Une pièce, nommée comme dans l'application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// Son numéro chez l'aspirateur.
    pub id: u32,
    /// Son nom, unique dans la carte.
    pub name: String,
}

/// Les pièces d'une carte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Rooms {
    pub(crate) map: u32,
    pub(crate) all: Vec<Room>,
}

impl Rooms {
    pub(crate) fn name(&self, id: u32) -> Option<&str> {
        self.all.iter().find(|room| room.id == id).map(|room| room.name.as_str())
    }
}

/// À quelle pièce appartient chaque case de la carte.
pub(crate) struct Outline {
    map: u32,
    width: usize,
    resolution: i64,
    origin: (i64, i64),
    cells: Vec<u8>,
}

impl Outline {
    /// La pièce à cet endroit.
    pub(crate) fn room(&self, (x, y): (i64, i64), rooms: &Rooms) -> Option<u32> {
        // Les numéros ne valent que pour leur carte.
        if self.map != 0 && rooms.map != 0 && self.map != rooms.map {
            return None;
        }
        let cell = |at: i64, origin: i64| {
            usize::try_from((at - origin + self.resolution / 2).div_euclid(self.resolution)).ok()
        };
        let (column, row) = (cell(x, self.origin.0)?, cell(y, self.origin.1)?);
        if column >= self.width {
            return None;
        }
        // Les deux premiers bits disent si la case est un mur ou un sol.
        let id = u32::from(self.cells.get(row.checked_mul(self.width)?.checked_add(column)?)? >> 2);
        rooms.name(id).map(|_| id)
    }
}

/// Un morceau de la carte que l'aspirateur envoie de lui-même.
pub(crate) enum Piece {
    Rooms(Rooms),
    Outline(Outline),
    Position((i64, i64)),
}

/// Lit un morceau de carte. `None` pour tout ce que Genkano n'utilise pas.
pub(crate) fn piece(whole: &[u8]) -> Option<Piece> {
    let mut whole: Value = serde_json::from_slice(whole).ok()?;
    let payload = match whole["payload"].take() {
        Value::String(text) => serde_json::from_str(&text).ok()?,
        payload => payload,
    };
    let count = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
    let data = &payload["data"];
    // Comment se suivent les morceaux d'un long message n'est pas connu.
    if count(&payload["protocol"]) != Some(MAP_DATA) || count(&data["offset"]) != Some(0) {
        return None;
    }
    let bytes = hexadecimal(data["data"].as_str()?)?;
    let (length, rest) = varint(&bytes)?;
    let body = rest.get(..usize::try_from(length).ok()?)?;
    match count(&data["channel_id"])? {
        channel::ROOMS => {
            let all = fields(body)?;
            rooms(number(&all, 3), &all, 4).map(Piece::Rooms)
        }
        channel::OUTLINE => outline(body).map(Piece::Outline),
        channel::POSITION => point(part(&fields(body)?, 1)?).map(Piece::Position),
        _ => None,
    }
}

/// Les pièces données avec l'état.
pub(crate) fn table(value: &Value) -> Option<Rooms> {
    let bytes = message(value)?;
    let whole = fields(&bytes)?;
    let all = fields(part(&whole, 1)?)?;
    rooms(number(&all, 1), &all, 3)
}

fn part<'a>(all: &[(u32, Field<'a>)], field: u32) -> Option<&'a [u8]> {
    all.iter().rev().find(|(known, _)| *known == field).map(|(_, value)| value.bytes())
}

/// Lit une liste de pièces. `kind` est le champ qui dit à quoi sert la pièce.
fn rooms(map: u64, all: &[(u32, Field<'_>)], kind: u32) -> Option<Rooms> {
    let mut found: Vec<Room> = Vec::new();
    for (_, room) in all.iter().filter(|(field, _)| *field == 2) {
        let room = fields(room.bytes())?;
        let id = u32::try_from(number(&room, 1)).ok()?;
        if id == 0 || found.len() >= MAX_ROOMS || found.iter().any(|known| known.id == id) {
            continue;
        }
        let given = part(&room, 2).map(|name| String::from_utf8_lossy(name).replace(char::is_control, " "));
        let given = given.map(|name| name.trim().chars().take(MAX_NAME).collect::<String>());
        let name = given.filter(|name| !name.is_empty()).unwrap_or_else(|| usual(part(&room, kind), id));
        // Deux pièces du même nom se distinguent par leur numéro.
        let name = if found.iter().any(|known| known.name == name) { format!("{name} ({id})") } else { name };
        found.push(Room { id, name });
    }
    (!found.is_empty()).then(|| Rooms { map: u32::try_from(map).unwrap_or_default(), all: found })
}

/// Le nom d'une pièce que la personne n'a pas nommée, comme le fait l'application.
fn usual(kind: Option<&[u8]>, id: u32) -> String {
    let kind = kind.and_then(fields).unwrap_or_default();
    let name = match number(&kind, 1) {
        1 => "Bureau",
        2 => "Chambre",
        3 => "Salle de bain",
        4 => "Cuisine",
        5 => "Salon",
        6 => "Salle à manger",
        7 => "Couloir",
        _ => return format!("Pièce {id}"),
    };
    match part(&kind, 2).and_then(fields).map_or(0, |index| number(&index, 1)) {
        0 => name.into(),
        index => format!("{name} {index}"),
    }
}

fn outline(body: &[u8]) -> Option<Outline> {
    let all = fields(body)?;
    let size = |field: u32| usize::try_from(number(&all, field)).ok();
    let (width, height, length) = (size(3)?, size(4)?, size(8)?);
    let cells = width.checked_mul(height).filter(|cells| (1..=MAX_CELLS).contains(cells))?;
    let resolution = i64::try_from(number(&all, 5)).ok().filter(|resolution| (1..=100).contains(resolution))?;
    let packed = part(&all, 7)?;
    let plain = if packed.len() == length { packed.to_vec() } else { unpack(packed, length)? };
    if plain.len() < cells {
        return None;
    }
    Some(Outline {
        map: u32::try_from(number(&all, 1)).unwrap_or_default(),
        width,
        resolution,
        origin: part(&all, 6).map_or(Some((0, 0)), point)?,
        cells: plain,
    })
}

/// Un endroit, dont les nombres peuvent être négatifs.
fn point(body: &[u8]) -> Option<(i64, i64)> {
    let all = fields(body)?;
    let signed = |field: u32| {
        let number = u32::try_from(number(&all, field)).ok()?;
        Some(i64::from((number >> 1) as i32 ^ -((number & 1) as i32)))
    };
    Some((signed(1)?, signed(2)?))
}

fn hexadecimal(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| char::from(byte).to_digit(16).and_then(|digit| u8::try_from(digit).ok());
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else { return None };
    pairs.iter().map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?)).collect()
}

/// Décompresse un bloc LZ4 qui doit donner exactement `length` octets.
fn unpack(block: &[u8], length: usize) -> Option<Vec<u8>> {
    if length > MAX_CELLS {
        return None;
    }
    let mut from = block.iter().copied();
    let mut plain = Vec::with_capacity(length);
    while let Some(token) = from.next() {
        for _ in 0..run(token >> 4, &mut from)? {
            plain.push(from.next()?);
        }
        if plain.len() > length {
            return None;
        }
        // Le dernier morceau n'a pas de répétition.
        let Some(low) = from.next() else { break };
        let back = usize::from(u16::from_le_bytes([low, from.next()?]));
        let again = run(token & 15, &mut from)? + 4;
        let start = plain.len().checked_sub(back).filter(|_| back > 0)?;
        if plain.len() + again > length {
            return None;
        }
        for at in start..start + again {
            plain.push(*plain.get(at)?);
        }
    }
    (plain.len() == length).then_some(plain)
}

fn run(short: u8, from: &mut impl Iterator<Item = u8>) -> Option<usize> {
    let mut all = usize::from(short);
    if short == 15 {
        loop {
            let more = from.next()?;
            all += usize::from(more);
            if more < 255 {
                break;
            }
        }
    }
    Some(all)
}

/// Demande la carte, comme l'application quand elle l'ouvre : à sa base, l'aspirateur ne
/// l'envoie pas de lui-même. Les deux valeurs partent l'une après l'autre, à la place de l'état.
pub(crate) fn watch(now_ms: u64) -> [String; 2] {
    let time = || Writer::default().number(1, now_ms.saturating_mul(1000));
    [written(&time().done()), written(&time().number(2, 1_u32).done())]
}

/// Écrit la commande qui nettoie ces pièces, dans cet ordre.
pub(crate) fn order(map: u32, rooms: &[u32], sequence: u32) -> String {
    let mut chosen = Writer::default();
    for (at, id) in (1_u32..).zip(rooms) {
        chosen = chosen.bytes(1, &Writer::default().number(1, *id).number(2, at).done());
    }
    let chosen = chosen.number(2, 1_u32).number(3, map).done();
    written(&Writer::default().number(1, 1_u32).number(2, sequence).bytes(4, &chosen).done())
}

#[cfg(test)]
pub(crate) mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::json;

    use super::*;

    fn kind(kind: u32, index: u32) -> Vec<u8> {
        Writer::default().number(1, kind).bytes(2, &Writer::default().number(1, index).done()).done()
    }

    /// La cuisine, et une chambre sans nom.
    fn listed(field: u32) -> Writer {
        let kitchen = Writer::default().number(1, 3_u32).text(2, "Cuisine").bytes(field, &kind(4, 1));
        let bedroom = Writer::default().number(1, 5_u32).bytes(field, &kind(2, 2));
        Writer::default().bytes(2, &kitchen.done()).bytes(2, &bedroom.done())
    }

    /// Les pièces comme les donne l'état.
    pub(crate) fn given() -> Value {
        written(&Writer::default().bytes(1, &listed(3).number(1, 8_u32).done()).done()).into()
    }

    fn sent(channel: u32, body: &[u8]) -> Vec<u8> {
        let bytes = STANDARD.decode(written(body)).unwrap();
        let data: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let payload = json!({"protocol": 41, "data": {"channel_id": channel, "clear_type": 0, "data_type": 0,
            "offset": 0, "len": bytes.len(), "data": data}});
        json!({"payload": payload.to_string()}).to_string().into_bytes()
    }

    fn zigzag(number: i32) -> u32 {
        ((number << 1) ^ (number >> 31)) as u32
    }

    fn place(x: i32, y: i32) -> Vec<u8> {
        Writer::default().number(1, zigzag(x)).number(2, zigzag(y)).done()
    }

    /// Quatre cases de 50 cm, à partir de (-100, -50) : cuisine, cuisine, chambre, rien.
    pub(crate) fn plan() -> Vec<u8> {
        let size = Writer::default().number(1, 8_u32).number(3, 2_u32).number(4, 2_u32).number(5, 50_u32);
        sent(4, &size.bytes(6, &place(-100, -50)).bytes(7, &[14, 14, 22, 252]).number(8, 4_u32).done())
    }

    pub(crate) fn at(x: i32, y: i32) -> Vec<u8> {
        sent(7, &Writer::default().bytes(1, &place(x, y)).done())
    }

    #[test]
    fn rooms_keep_the_names_of_the_application() {
        let expected = Rooms {
            map: 8,
            all: vec![Room { id: 3, name: "Cuisine".into() }, Room { id: 5, name: "Chambre 2".into() }],
        };
        assert_eq!(table(&given()), Some(expected.clone()));
        let Some(Piece::Rooms(rooms)) = piece(&sent(5, &listed(4).number(3, 8_u32).done())) else { panic!() };
        assert_eq!(rooms, expected);
        assert_eq!(table(&json!("AA==")), None);
    }

    #[test]
    fn a_place_belongs_to_a_room() {
        let rooms = table(&given()).unwrap();
        let Some(Piece::Outline(outline)) = piece(&plan()) else { panic!() };
        let room = |x, y| {
            let Some(Piece::Position(place)) = piece(&at(x, y)) else { panic!() };
            outline.room(place, &rooms)
        };
        assert_eq!((room(-100, -50), room(-55, -45), room(-90, 10)), (Some(3), Some(3), Some(5)));
        assert_eq!((room(-50, 0), room(-200, 0), room(0, -50), room(-100, 500)), (None, None, None, None));
        assert_eq!(outline.room((-100, -50), &Rooms { map: 9, ..rooms }), None);
    }

    #[test]
    fn a_broken_piece_is_ignored() {
        for wrong in
            [&b"abc"[..], b"{}", br#"{"payload":{"protocol":41,"data":{"offset":0,"channel_id":4,"data":"0g"}}}"#]
        {
            assert!(piece(wrong).is_none());
        }
        assert!(piece(&sent(4, &Writer::default().number(3, u32::MAX).number(4, u32::MAX).done())).is_none());
    }

    #[test]
    fn a_compressed_block_is_read() {
        // « abcabcabcabcabcabcabcabcabcabcx », par la règle du format : trois lettres, puis 24 répétées, puis le reste.
        let block = [&[0x3f][..], b"abc", &[3, 0, 5], &[0x40], b"abcx"].concat();
        assert_eq!(unpack(&block, 31).unwrap(), b"abcabcabcabcabcabcabcabcabcabcx");
        assert_eq!((unpack(&block, 30), unpack(&block, 40), unpack(&[0x10, 1, 9, 0], 5)), (None, None, None));
    }

    #[test]
    fn an_order_names_the_rooms() {
        // Écrit à la main d'après les fichiers .proto.
        let bytes = STANDARD.decode(order(8, &[3, 5], 9)).unwrap();
        assert_eq!(
            bytes,
            [22, 8, 1, 16, 9, 34, 16, 10, 4, 8, 3, 16, 1, 10, 4, 8, 5, 16, 2]
                .into_iter()
                .chain([16, 1, 24, 8])
                .collect::<Vec<_>>()
        );
    }
}
