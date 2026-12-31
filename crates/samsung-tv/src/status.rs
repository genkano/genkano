//! Ce que le téléviseur dit de lui-même, même en veille légère.

use serde::Deserialize;

pub const PATH: &str = "/api/v2/";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Absent si ce modèle ne le dit pas.
    pub on: Option<bool>,
    pub model: Option<String>,
    /// L'adresse matérielle, pour le réveiller.
    pub hardware: Option<[u8; 6]>,
}

#[derive(Deserialize)]
struct Page {
    device: Description,
}

#[derive(Deserialize)]
struct Description {
    #[serde(rename = "PowerState")]
    power: Option<String>,
    #[serde(rename = "modelName")]
    model: Option<String>,
    #[serde(rename = "wifiMac")]
    hardware: Option<String>,
}

/// Rend `None` si ce n'est pas un téléviseur Samsung.
pub fn read(page: &str) -> Option<Status> {
    let Description { power, model, hardware } = serde_json::from_str::<Page>(page).ok()?.device;
    Some(Status {
        on: power.map(|power| power.eq_ignore_ascii_case("on")),
        model: model.map(|model| model.trim().chars().take(60).collect()).filter(|model: &String| !model.is_empty()),
        hardware: hardware.as_deref().and_then(address),
    })
}

fn address(text: &str) -> Option<[u8; 6]> {
    let mut parts = text.trim().split([':', '-']);
    let mut bytes = [0; 6];
    for byte in &mut bytes {
        *byte = parts.next().filter(|part| part.len() == 2).and_then(|part| u8::from_str_radix(part, 16).ok())?;
    }
    (parts.next().is_none() && bytes != [0; 6]).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_read() {
        let page = r#"{"device":{"PowerState":"standby","modelName":"QN65Q60RAFXZA","wifiMac":"64:1C:b0:01:02:03","os":"Tizen"},"version":"2.0.25"}"#;
        let expected = Status {
            on: Some(false),
            model: Some("QN65Q60RAFXZA".into()),
            hardware: Some([0x64, 0x1c, 0xb0, 1, 2, 3]),
        };
        assert_eq!(read(page), Some(expected));
        assert_eq!(read(r#"{"device":{"wifiMac":"none"}}"#), Some(Status::default()));
        assert_eq!(read("<html>"), None);
        for wrong in ["", "00:00:00:00:00:00", "64:1C:b0:01:02", "64:1C:b0:01:02:03:04", "+1:1C:b0:01:02:0é"] {
            assert_eq!(address(wrong), None, "{wrong}");
        }
    }
}
