use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use genkano_link::wire::{Value as Field, Writer, fields, put_varint, varint};
use genkano_model::{Capability, Device, DeviceId, Percent, Vacuum, VacuumOrder};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Les valeurs d'un aspirateur, par numéro.
pub(crate) const CONTROL: &str = "152";
pub(crate) const STATUS: &str = "153";
pub(crate) const BATTERY: &str = "163";
pub(crate) const STATION: &str = "173";

/// Ce qu'un aspirateur fait, selon lui.
mod doing {
    pub(super) const STANDBY: u64 = 0;
    pub(super) const SLEEP: u64 = 1;
    pub(super) const FAULT: u64 = 2;
    pub(super) const CHARGING: u64 = 3;
    pub(super) const GO_HOME: u64 = 7;
}

/// Ce qu'il accepte de faire.
mod method {
    pub(super) const START: u64 = 0;
    pub(super) const GO_HOME: u64 = 6;
    pub(super) const PAUSE: u64 = 13;
    pub(super) const RESUME: u64 = 14;
}

/// Un aspirateur du compte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Listed {
    pub(crate) serial: String,
    pub(crate) model: String,
    pub(crate) name: String,
}

/// Une valeur d'un aspirateur est un texte, ou parfois un nombre.
pub(crate) type Points = Map<String, Value>;

/// Les aspirateurs trouvés avec leurs valeurs, puis les autres modèles.
type Found = (Vec<(Listed, Points)>, Vec<String>);

/// Les aspirateurs d'une réponse avec leurs dernières valeurs connues, puis le modèle de
/// ce que Genkano ne montre pas. `None` si la réponse n'est pas une liste.
pub(crate) fn read(data: &Value) -> Option<Found> {
    // Un compte sans appareil n'a parfois pas de liste du tout.
    let Some(all) = data.as_object()?.get("devices").filter(|all| !all.is_null()) else {
        return Some(Default::default());
    };
    let (mut found, mut others) = (Vec::new(), Vec::new());
    for raw in all.as_array()? {
        let raw = &raw["device"];
        let text = |name: &str| raw[name].as_str().map(str::trim).filter(|text| !text.is_empty());
        let (Some(serial), Some(model)) = (text("device_sn"), text("device_model")) else { continue };
        let points = raw["dps"].as_object().cloned().unwrap_or_default();
        // Ils vont dans un sujet du courtier.
        let plain = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        // Le T2351 est le X10 Pro Omni. Un autre aspirateur parle la même langue s'il a
        // cette valeur ; les plus anciens en parlent une autre.
        if !plain(serial) || !plain(model) || !(model.starts_with("T2351") || points.contains_key(STATUS)) {
            others.push(model.to_owned());
            continue;
        }
        let name = text("alias_name").or(text("device_name")).unwrap_or("Aspirateur eufy").to_owned();
        found.push((Listed { serial: serial.into(), model: model.into(), name }, points));
    }
    others.sort();
    others.dedup();
    Some((found, others))
}

impl Listed {
    pub(crate) fn id(&self) -> Option<DeviceId> {
        DeviceId::new(self.serial.clone()).ok()
    }

    pub(crate) fn device(&self) -> Option<Device> {
        Some(Device {
            id: self.id()?,
            name: self.name.clone(),
            placement: None,
            capabilities: [Capability::Vacuum, Capability::Battery].into(),
            thermostat: None,
            actions: Default::default(),
        })
    }
}

/// Lit un message, écrit avec sa longueur puis en base 64.
pub(crate) fn message(value: &Value) -> Option<Vec<u8>> {
    let bytes = STANDARD.decode(value.as_str()?).ok()?;
    let (length, rest) = varint(&bytes)?;
    Some(rest.get(..usize::try_from(length).ok()?)?.to_vec())
}

pub(crate) fn written(message: &[u8]) -> String {
    let mut bytes = Vec::new();
    put_varint(&mut bytes, message.len() as u64);
    bytes.extend(message);
    STANDARD.encode(bytes)
}

pub(crate) fn number(all: &[(u32, Field<'_>)], field: u32) -> u64 {
    all.iter().rev().find(|(known, _)| *known == field).map_or(0, |(_, value)| value.number())
}

/// Où en est un aspirateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Activity {
    pub(crate) vacuum: Vacuum,
    /// Un nettoyage est commencé : il peut reprendre où il en était.
    pub(crate) started: bool,
}

/// Lit ce que fait un aspirateur. Certains états ne se comprennent qu'avec le précédent.
pub(crate) fn activity(value: &Value, before: Option<Activity>) -> Option<Activity> {
    let message = message(value)?;
    let all = fields(&message)?;
    let paused = |field: u32| {
        let part = all.iter().find(|(known, _)| *known == field).map(|(_, part)| part.bytes());
        part.and_then(fields).is_some_and(|part| number(&part, 1) == 1)
    };
    let started = before.is_some_and(|before| before.started);
    // La cartographie, le nettoyage, la croisière.
    let task_paused = [5, 6, 9].into_iter().any(paused);
    let (vacuum, started) = match number(&all, 2) {
        doing::STANDBY => (Vacuum::Paused, started || paused(6)),
        // Il s'endort là où il était.
        doing::SLEEP if before.is_some_and(|before| before.vacuum == Vacuum::Docked) => (Vacuum::Docked, false),
        doing::SLEEP => (Vacuum::Paused, started),
        doing::FAULT => (Vacuum::Stuck, started),
        doing::CHARGING => (Vacuum::Docked, false),
        doing::GO_HOME if paused(8) => (Vacuum::Paused, false),
        doing::GO_HOME => (Vacuum::Returning, false),
        // Une version future peut ajouter des états : il travaille.
        _ if task_paused => (Vacuum::Paused, true),
        _ => (Vacuum::Cleaning, true),
    };
    Some(Activity { vacuum, started })
}

pub(crate) fn battery(value: &Value) -> Option<Percent> {
    let level = value.as_u64().or_else(|| value.as_str()?.trim().parse().ok())?;
    Percent::new(u8::try_from(level).ok()?).ok()
}

/// L'eau d'une base, en mots. Un aspirateur n'en dit parfois qu'une partie.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Water {
    /// L'eau propre qui reste.
    pub clean: Option<String>,
    /// L'eau sale à vider.
    pub dirty: Option<String>,
}

/// Lit l'eau dans l'état de la base. Ce qui manque n'est pas dit, et non vide.
pub(crate) fn water(value: &Value) -> Option<Water> {
    let message = message(value)?;
    let all = fields(&message)?;
    let level = |field: u32| {
        Some(match number(&all, field) {
            1 => "Moins de 25 %",
            2 => "De 25 à 50 %",
            3 => "De 50 à 75 %",
            4 => "Plus de 75 %",
            _ => return None,
        })
    };
    // Un réservoir vide arrive comme un nombre sans valeur.
    let exact = all.iter().rev().find(|(field, _)| *field == 5).and_then(|(_, part)| fields(part.bytes()));
    let clean = exact.map(|part| format!("{} %", number(&part, 1).min(100)));
    Some(Water { clean: clean.or_else(|| level(3).map(Into::into)), dirty: level(4).map(Into::into) })
}

/// Écrit une commande, avec un numéro que l'aspirateur répète.
pub(crate) fn order(order: VacuumOrder, started: bool, number: u32) -> String {
    let method = match order {
        VacuumOrder::Clean if started => method::RESUME,
        VacuumOrder::Clean => method::START,
        VacuumOrder::Pause => method::PAUSE,
        VacuumOrder::Dock => method::GO_HOME,
    };
    let message = Writer::default().number(1, method).number(2, number);
    // Un nettoyage complet, une seule fois.
    let message =
        if method == method::START { message.bytes(3, &Writer::default().number(1, 1_u32).done()) } else { message };
    written(&message.done())
}

/// Le numéro d'une commande que l'aspirateur refuse.
pub(crate) fn refusal(value: &Value) -> Option<u32> {
    let message = message(value)?;
    let all = fields(&message)?;
    let refused = all.iter().any(|(field, value)| *field == 3 && matches!(value, Field::Number(1..)));
    refused.then(|| u32::try_from(number(&all, 2)).ok())?
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// Un état, avec la sous-partie qui l'accompagne.
    pub(crate) fn status(state: u32, part: Option<(u32, u32)>) -> Value {
        let message = Writer::default().bytes(1, &[]).number(2, state);
        let message = match part {
            Some((field, run)) => message.bytes(field, &Writer::default().number(1, run).done()),
            None => message,
        };
        written(&message.done()).into()
    }

    #[test]
    fn a_status_says_what_the_robot_does() {
        let on = |vacuum, started| Some(Activity { vacuum, started });
        for (value, before, expected) in [
            (status(3, Some((3, 1))), None, on(Vacuum::Docked, false)),
            (status(5, Some((6, 0))), None, on(Vacuum::Cleaning, true)),
            (status(5, Some((6, 1))), None, on(Vacuum::Paused, true)),
            (status(0, None), on(Vacuum::Cleaning, true), on(Vacuum::Paused, true)),
            (status(0, None), None, on(Vacuum::Paused, false)),
            (status(7, Some((8, 0))), on(Vacuum::Cleaning, true), on(Vacuum::Returning, false)),
            (status(7, Some((8, 1))), None, on(Vacuum::Paused, false)),
            (status(1, None), on(Vacuum::Docked, false), on(Vacuum::Docked, false)),
            (status(1, None), on(Vacuum::Paused, true), on(Vacuum::Paused, true)),
            (status(2, None), on(Vacuum::Cleaning, true), on(Vacuum::Stuck, true)),
            (status(8, None), None, on(Vacuum::Cleaning, true)),
        ] {
            assert_eq!(activity(&value, before), expected, "{value} {before:?}");
        }
        for wrong in [json!("pas du tout"), json!(5), json!("/w=="), json!("BQ==")] {
            assert_eq!(activity(&wrong, None), None, "{wrong}");
        }
    }

    #[test]
    fn an_order_is_written_as_the_application_does() {
        // Calculé avec protobufjs et les fichiers .proto du projet homebridge-eufy-robovac-matter, sauf
        // le zéro de la première commande, que protobuf permet de taire.
        for (asked, started, expected) in [
            (VacuumOrder::Clean, false, "BhB7GgIIAQ=="),
            (VacuumOrder::Clean, true, "BAgOEHs="),
            (VacuumOrder::Pause, false, "BAgNEHs="),
            (VacuumOrder::Dock, true, "BAgGEHs="),
        ] {
            assert_eq!(order(asked, started, 123), expected, "{asked:?}");
        }
    }

    #[test]
    fn a_refusal_names_its_order() {
        let answer =
            |result: u32| written(&Writer::default().number(1, 6_u32).number(2, 9_u32).number(3, result).done());
        assert_eq!(refusal(&answer(1).into()), Some(9));
        assert_eq!(refusal(&answer(0).into()), None);
        // Une commande répétée n'est pas un refus.
        assert_eq!(refusal(&order(VacuumOrder::Clean, false, 9).into()), None);
    }

    #[test]
    fn a_battery_is_a_percentage() {
        let level = |value| battery(&value).map(Percent::get);
        assert_eq!(
            (level(json!("87")), level(json!(100)), level(json!("101")), level(json!(""))),
            (Some(87), Some(100), None, None)
        );
    }

    #[test]
    fn water_is_told_only_when_known() {
        let station = |message: Writer| water(&written(&message.done()).into()).map(|water| (water.clean, water.dirty));
        let exact = |level: u32| Writer::default().bytes(5, &Writer::default().number(1, level).done());
        assert_eq!(station(exact(76).number(3, 4_u32)), Some((Some("76 %".into()), None)));
        assert_eq!(station(exact(0)), Some((Some("0 %".into()), None)));
        let rough = Writer::default().number(3, 2_u32).number(4, 4_u32);
        assert_eq!(station(rough), Some((Some("De 25 à 50 %".into()), Some("Plus de 75 %".into()))));
        assert_eq!(station(Writer::default().bytes(2, &[8, 1])), Some((None, None)));
        assert_eq!(water(&json!("?")), None);
    }

    #[test]
    fn only_robots_that_speak_this_language_are_listed() {
        let data = json!({"devices": [
            {"device": {"device_sn": "AAA", "device_model": "T2351", "alias_name": "Robert"}},
            {"device": {"device_sn": "BBB", "device_model": "T2320", "device_name": "X9", "dps": {"153": "AA=="}}},
            {"device": {"device_sn": "CCC", "device_model": "T2118", "dps": {"15": "x"}}},
            {"device": {"device_sn": "a/#", "device_model": "T2351"}},
            {"device": {"device_model": "T2351"}},
        ]});
        let (found, others) = read(&data).unwrap();
        let names: Vec<_> = found.iter().map(|(listed, _)| listed.name.as_str()).collect();
        assert_eq!((names, others), (vec!["Robert", "X9"], vec!["T2118".to_owned(), "T2351".to_owned()]));
        assert_eq!(read(&json!({"devices": null})), Some(Default::default()));
        assert_eq!(read(&json!(null)), None);
    }
}
