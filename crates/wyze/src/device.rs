use genkano_model::{Capability, Device, DeviceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Ce que Genkano montre d'un appareil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Plug,
    Camera,
}

/// Un appareil du compte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Listed {
    pub(crate) mac: String,
    pub(crate) model: String,
    pub(crate) name: String,
    pub(crate) kind: Kind,
}

/// Les appareils d'une réponse, et le genre de ceux que Genkano ne montre pas.
/// `None` si la réponse n'est pas une liste.
pub(crate) fn read(data: &Value) -> Option<(Vec<Listed>, Vec<String>)> {
    let mut found = Vec::new();
    let mut others = Vec::new();
    for raw in data["device_list"].as_array()? {
        let text = |name: &str| raw[name].as_str().map(str::trim).filter(|text| !text.is_empty());
        let (Some(mac), Some(model)) = (text("mac"), text("product_model")) else { continue };
        // Une prise extérieure en contient deux, listées à part : elle-même ne commande rien.
        if model == "WLPPO" {
            continue;
        }
        let kind = match text("product_type").unwrap_or_default() {
            "Plug" | "OutdoorPlug" => Kind::Plug,
            "Camera" => Kind::Camera,
            other => {
                others.push(other.to_owned());
                continue;
            }
        };
        let name = text("nickname").unwrap_or(model).to_owned();
        found.push(Listed { mac: mac.into(), model: model.into(), name, kind });
    }
    others.sort();
    others.dedup();
    Some((found, others))
}

impl Listed {
    pub(crate) fn id(&self) -> Option<DeviceId> {
        DeviceId::new(self.mac.clone()).ok()
    }

    pub(crate) fn device(&self) -> Option<Device> {
        // Une caméra n'a pas de marche : « tout éteindre » ne doit pas l'arrêter.
        let capabilities = match self.kind {
            Kind::Plug => [Capability::Power].into(),
            Kind::Camera => Default::default(),
        };
        Some(Device {
            id: self.id()?,
            name: self.name.clone(),
            placement: None,
            capabilities,
            thermostat: None,
            actions: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn plugs_and_cameras_are_read() {
        let one = |mac: &str, model: &str, kind: &str, name: &str| json!({"mac": mac, "product_model": model, "product_type": kind, "nickname": name});
        let list = json!({"device_list": [
            one("A", "WLPPO", "OutdoorPlug", "Dehors"),
            one("A-0001", "WLPPO-SUB", "OutdoorPlug", "Guirlande"),
            one("B", "WYZE_CAKP2JFUS", "Camera", ""),
            one("C", "WLPA19", "Light", "Lampe"),
            one("", "WLPP1", "Plug", "Sans numéro"),
        ]});
        let (found, others) = read(&list).unwrap();
        assert_eq!(others, ["Light"]);
        let devices: Vec<_> = found.iter().filter_map(Listed::device).collect();
        assert_eq!(devices.len(), 2);
        assert_eq!((devices[0].name.as_str(), devices[0].capabilities.len()), ("Guirlande", 1));
        assert_eq!((devices[1].name.as_str(), devices[1].capabilities.len()), ("WYZE_CAKP2JFUS", 0));
        assert!(read(&json!({})).is_none());
    }
}
