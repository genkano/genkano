//! La connexion ouverte avec le service, par SignalR en JSON : des messages séparés
//! par le caractère 0x1e, après une poignée de main.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::device::{self, Listed, Values};

/// La fin de chaque message.
const END: char = '\u{1e}';

/// Le premier message envoyé.
pub(crate) fn handshake() -> String {
    format!("{}{END}", json!({"protocol": "json", "version": 1}))
}

/// Prouve au service que la maison est toujours là.
pub(crate) fn ping() -> String {
    format!("{}{END}", json!({"type": 6}))
}

/// Demande les appareils d'un logement et leurs changements.
pub(crate) fn subscribe(location: Value) -> String {
    let call = json!({"type": 1, "invocationId": "1", "target": "SubscribeToLocation", "arguments": [location]});
    format!("{call}{END}")
}

/// Ce que dit le service.
#[derive(Debug, PartialEq)]
pub(crate) enum Heard {
    /// La poignée de main est acceptée.
    Welcome,
    /// L'abonnement est refusé.
    Refused,
    /// Tous les appareils, et le genre de ceux que la maison ne montre pas.
    Devices(Vec<Listed>, BTreeSet<String>),
    /// Un appareil ajouté ou changé.
    Added(Vec<Listed>),
    /// Des valeurs, par appareil.
    Values(Vec<(Target, Values)>),
    /// Le service ferme la connexion.
    Closed,
}

/// L'appareil que désigne une valeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Id(u64),
    HiloId(String),
}

/// Lit un message, qui en contient parfois plusieurs.
pub(crate) fn read(text: &str) -> Vec<Heard> {
    text.split(END).filter(|one| !one.is_empty()).filter_map(|one| heard(&serde_json::from_str(one).ok()?)).collect()
}

fn heard(message: &Value) -> Option<Heard> {
    let Some(kind) = message["type"].as_u64() else {
        // La réponse à la poignée de main n'a pas de genre.
        return Some(if message["error"].is_null() { Heard::Welcome } else { Heard::Closed });
    };
    match kind {
        1 => {
            let arguments = message["arguments"].as_array()?;
            // La liste est le premier argument, ou les arguments eux-mêmes.
            let all = arguments.first().and_then(Value::as_array).unwrap_or(arguments);
            match message["target"].as_str()? {
                "DeviceListInitialValuesReceived" => {
                    let mut others = BTreeSet::new();
                    let read = |raw| {
                        let listed = Listed::read(raw);
                        if listed.is_none() {
                            others.insert(raw["type"].as_str().unwrap_or("?").chars().take(40).collect());
                        }
                        listed
                    };
                    let known = all.iter().filter_map(read).collect();
                    Some(Heard::Devices(known, others))
                }
                "DeviceAdded" => Some(Heard::Added(all.iter().filter_map(Listed::read).collect())),
                "DevicesValuesReceived" => Some(Heard::Values(all.iter().filter_map(value).collect())),
                _ => None,
            }
        }
        3 if !message["error"].is_null() => Some(Heard::Refused),
        7 => Some(Heard::Closed),
        _ => None,
    }
}

/// Une valeur d'un appareil.
fn value(raw: &Value) -> Option<(Target, Values)> {
    let target = match raw["deviceId"].as_u64().filter(|&id| id > 0) {
        Some(id) => Target::Id(id),
        None => Target::HiloId(raw["hiloId"].as_str()?.to_owned()),
    };
    let value = &raw["value"];
    let number = || value.as_f64().or_else(|| value.as_str()?.trim().parse().ok());
    let truth = || match value {
        Value::Bool(value) => Some(*value),
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "true" | "on" | "1" => Some(true),
            "false" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => value.as_f64().map(|value| value != 0.0),
    };
    let none = Values::default;
    let values = match raw["attribute"].as_str()? {
        "CurrentTemperature" => Values { temperature: number().and_then(device::celsius), ..none() },
        "TargetTemperature" => Values { target: number().and_then(device::celsius), ..none() },
        "MinTempSetpoint" => Values { coldest: number().and_then(device::celsius), ..none() },
        "MaxTempSetpoint" => Values { warmest: number().and_then(device::celsius), ..none() },
        "CoolTemperatureSet" => Values { cool: number(), ..none() },
        "Humidity" => Values { humidity: number().and_then(device::humidity), ..none() },
        "Power" => Values { power: number().and_then(device::watts), ..none() },
        "Heating" => Values { heating: number().map(|part| part > 0.0), ..none() },
        "OnOff" => Values { on: truth(), ..none() },
        // De 0 à 1.
        "Intensity" => Values { level: number().and_then(|part| device::percent(part * 100.0)), ..none() },
        "Hue" => Values { hue: number().and_then(device::hue), ..none() },
        "Saturation" => Values { saturation: number().and_then(device::percent), ..none() },
        "ColorTemperature" => Values { white: number().and_then(device::mired), ..none() },
        "Thermostat24VMode" => Values { mode: value.as_str().map(str::to_owned), ..none() },
        "CurrentState" => Values { heating: value.as_str().map(device::is_heating), ..none() },
        "Disconnected" => Values { offline: truth(), ..none() },
        _ => return None,
    };
    Some((target, values))
}

/// L'adresse de la deuxième négociation, chez le service de connexions.
pub(crate) fn negotiation(url: &str) -> Option<String> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let and = if query.is_empty() { "" } else { "&" };
    path.starts_with("http").then(|| format!("{}/negotiate?{query}{and}negotiateVersion=1", path.trim_end_matches('/')))
}

/// L'adresse de la connexion, avec le numéro obtenu.
pub(crate) fn connection(url: &str, token: &str) -> String {
    let and = if url.contains('?') { '&' } else { '?' };
    let token: String = token.bytes().fold(String::new(), |written, byte| {
        let plain = byte.is_ascii_alphanumeric() || b"-._~".contains(&byte);
        if plain { written + &char::from(byte).to_string() } else { format!("{written}%{byte:02X}") }
    });
    format!("{url}{and}id={token}")
}

#[cfg(test)]
mod tests {
    use genkano_model::State;

    use super::*;
    use crate::device::Kind;

    #[test]
    fn messages_are_read_one_by_one() {
        let list = json!({"type": 1, "target": "DeviceListInitialValuesReceived",
            "arguments": [[{"id": 5, "type": "Outlet", "name": "Prise"}, {"id": 6, "type": "Gateway"}]]});
        let text = format!("{{}}{END}{}{list}{END}{{\"type\":3,\"invocationId\":\"1\"}}{END}", ping());
        let heard = read(&text);
        assert_eq!(heard[0], Heard::Welcome);
        assert!(
            matches!(&heard[1], Heard::Devices(all, others) if all.len() == 1 && all[0].name == "Prise" && others.contains("Gateway"))
        );
        assert_eq!(heard.len(), 2);
        assert_eq!(read("{\"error\":\"non\"}\u{1e}{\"type\":3,\"error\":\"non\"}"), [Heard::Closed, Heard::Refused]);
        assert_eq!(read("{\"type\":7}\u{1e}n'importe quoi\u{1e}"), [Heard::Closed]);
    }

    #[test]
    fn values_are_read_whatever_their_writing() {
        let read_one = |attribute: &str, value: Value| {
            let raw = json!({"deviceId": 5, "attribute": attribute, "value": value});
            let heard = heard(&json!({"type": 1, "target": "DevicesValuesReceived", "arguments": [[raw]]}))?;
            let Heard::Values(mut all) = heard else { return None };
            let (target, values) = all.pop()?;
            assert_eq!(target, Target::Id(5));
            values.states(Kind::Light).pop()
        };
        assert_eq!(read_one("OnOff", true.into()), Some(State::Power(true)));
        assert_eq!(read_one("OnOff", "off".into()), Some(State::Power(false)));
        let half = device::percent(50.0).map(State::Brightness);
        assert_eq!(read_one("Intensity", 0.5.into()), half);
        assert_eq!(read_one("Intensity", "0.5".into()), half);
        assert_eq!(read_one("Power", json!(1500)), device::watts(1500.0).map(State::Consumption));
        assert_eq!(read_one("Humidity", json!(0)), None);
        assert_eq!(read_one("WifiStatus", json!(3)), None);
        let raw = json!({"deviceId": 0, "hiloId": "urn", "attribute": "Disconnected", "value": "true"});
        assert_eq!(value(&raw).unwrap().0, Target::HiloId("urn".into()));
    }

    #[test]
    fn addresses_keep_their_question() {
        let url = "https://device.hiloenergie.com/client/?hub=devicehub&x=1";
        let asked = "https://device.hiloenergie.com/client/negotiate?hub=devicehub&x=1&negotiateVersion=1";
        assert_eq!(negotiation(url).unwrap(), asked);
        assert_eq!(connection(url, "a/b="), format!("{url}&id=a%2Fb%3D"));
        assert_eq!(negotiation("ftp://a"), None);
    }
}
