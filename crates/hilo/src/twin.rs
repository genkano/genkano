//! Les valeurs de tous les appareils d'un logement, en une question GraphQL.

use serde_json::{Value, json};

use crate::device::{self, Values};

/// Seulement ce qui est lu ci-dessous.
const QUERY: &str = "query getLocation($locationHiloId: String!) {
  getLocation(id: $locationHiloId) {
    devices {
      deviceType
      hiloId
      connectionStatus
      ... on BasicThermostat {
        ambientHumidity
        ambientTemperature { value kind }
        ambientTempSetpoint { value kind }
        maxAmbientTempSetpoint { value kind }
        minAmbientTempSetpoint { value kind }
        power { value kind }
      }
      ... on HeatingFloorThermostat {
        ambientHumidity
        ambientTemperature { value kind }
        ambientTempSetpoint { value kind }
        maxAmbientTempSetpoint { value kind }
        minAmbientTempSetpoint { value kind }
        power { value kind }
      }
      ... on LowVoltageThermostat {
        ambientHumidity
        ambientTemperature { value kind }
        ambientTempSetpoint { value kind }
        maxAmbientTempSetpoint { value kind }
        minAmbientTempSetpoint { value kind }
        coolTempSetpoint { value }
        mode
        currentState
        power { value kind }
      }
      ... on BasicLight { state level hue saturation colorTemperature }
      ... on BasicDimmer { state level power { value kind } }
      ... on BasicSwitch { state power { value kind } }
      ... on BasicChargeController { state power { value kind } }
      ... on WaterHeater { state probeTemp { value kind } power { value kind } }
      ... on BasicEVCharger { status power { value kind } }
    }
  }
}";

/// La question, pour ce logement.
pub(crate) fn question(location: &str) -> Vec<u8> {
    json!({"query": QUERY, "variables": {"locationHiloId": location}}).to_string().into_bytes()
}

/// Les valeurs par nom d'appareil. Rend `None` si le service n'a pas répondu à la
/// question.
pub(crate) fn read(answer: &[u8]) -> Option<Vec<(String, Values)>> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let devices = answer["data"]["getLocation"]["devices"].as_array()?;
    Some(devices.iter().filter_map(|raw| Some((raw["hiloId"].as_str()?.to_owned(), values(raw)))).collect())
}

fn values(raw: &Value) -> Values {
    let text = |name: &str| raw[name].as_str();
    let number = |name: &str| raw[name].as_f64();
    let degrees = |name: &str| raw[name]["value"].as_f64();
    let celsius = |name: &str| degrees(name).and_then(device::celsius);
    let power = &raw["power"];
    let scale = power["kind"]
        .as_str()
        .map_or(1.0, |kind| if kind.to_ascii_lowercase().starts_with('k') { 1000.0 } else { 1.0 });
    let watts = power["value"].as_f64().map(|value| value * scale);
    // Une borne libre (1) ou hors service (0) garde la puissance de la dernière recharge.
    let idle = matches!(raw["status"].as_u64(), Some(0 | 1));
    let limit = |name: &str| celsius(name).filter(|limit| limit.get() != 0);
    Values {
        offline: text("connectionStatus").map(|status| status.eq_ignore_ascii_case("DISCONNECTED")),
        temperature: celsius("ambientTemperature").or_else(|| celsius("probeTemp")),
        target: celsius("ambientTempSetpoint"),
        coldest: limit("minAmbientTempSetpoint"),
        warmest: limit("maxAmbientTempSetpoint"),
        humidity: number("ambientHumidity").and_then(device::humidity),
        power: if idle { device::watts(0.0) } else { watts.and_then(device::watts) },
        heating: text("currentState").map(device::is_heating),
        on: text("state").map(|state| state.eq_ignore_ascii_case("ON")),
        level: number("level").and_then(device::percent),
        hue: number("hue").and_then(device::hue),
        saturation: number("saturation").and_then(device::percent),
        white: number("colorTemperature").and_then(device::mired),
        mode: text("mode").map(str::to_owned),
        cool: degrees("coolTempSetpoint"),
    }
}

#[cfg(test)]
mod tests {
    use genkano_model::{Percent, Watts};

    use super::*;

    fn one(mut raw: Value) -> Values {
        raw["hiloId"] = "urn".into();
        let answer = json!({"data": {"getLocation": {"devices": [raw]}}}).to_string();
        read(answer.as_bytes()).unwrap().remove(0).1
    }

    #[test]
    fn a_thermostat_is_read() {
        let values = one(json!({"deviceType": "Tstat", "connectionStatus": "CONNECTED",
            "ambientTemperature": {"value": 20.62, "kind": "DEGREE_CELSIUS"}, "ambientTempSetpoint": {"value": 21.5},
            "ambientHumidity": 41, "power": {"value": 1.25, "kind": "KILOWATT"},
            "minAmbientTempSetpoint": {"value": 5}, "maxAmbientTempSetpoint": {"value": 0}}));
        assert_eq!((values.temperature.unwrap().get(), values.target.unwrap().get()), (206, 215));
        assert_eq!((values.coldest.unwrap().get(), values.warmest), (50, None));
        assert_eq!((values.power, values.humidity), (Watts::new(1250).ok(), Percent::new(41).ok()));
        assert_eq!(values.offline, Some(false));
    }

    #[test]
    fn a_free_charger_uses_nothing() {
        let charger = |status: u8| one(json!({"status": status, "power": {"value": 7.2, "kind": "KILOWATT"}})).power;
        assert_eq!((charger(1), charger(2)), (Watts::new(0).ok(), Watts::new(7200).ok()));
    }

    #[test]
    fn an_error_is_not_an_empty_house() {
        assert_eq!(read(br#"{"errors":[{"message":"non"}]}"#), None);
        assert_eq!(read(br#"{"data":{"getLocation":null}}"#), None);
        assert_eq!(read(b"<html>"), None);
        assert_eq!(read(br#"{"data":{"getLocation":{"devices":[]}}}"#), Some(Vec::new()));
        // Un appareil que cette partie du service ne connaît pas encore.
        assert_eq!(one(json!({"__typename": "BasicDevice", "connectionStatus": null})), Values::default());
    }

    #[test]
    fn the_question_names_the_home() {
        let asked: Value = serde_json::from_slice(&question("urn:maison")).unwrap();
        assert_eq!(asked["variables"]["locationHiloId"], "urn:maison");
    }
}
