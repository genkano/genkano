//! Les messages de la connexion ouverte.

use serde_json::{Value, json};

/// Ce que dit un changement : un numéro ou un nom, et sa valeur.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Said {
    Point(u64, Value),
    Code(String, Value),
}

/// Une nouvelle d'un appareil.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum News {
    Values(Vec<Said>),
    Online(bool),
    Named(String),
    /// Il entre dans le compte, ou en sort.
    Moved,
}

/// Ce qui demande les nouvelles de logements et d'appareils. Un appareil dit les
/// siennes par numéros (`true`) ou par noms.
pub(crate) fn follow(homes: &[String], devices: &[(&str, bool)]) -> String {
    let devices: Vec<_> = devices.iter().map(|(id, points)| json!({"id": id, "points": points})).collect();
    json!({"homes": homes, "devices": devices}).to_string()
}

/// Lit un message. Rend `None` pour ce qui ne concerne pas la maison.
pub(crate) fn read(text: &str) -> Option<(String, News)> {
    let message: Value = serde_json::from_str(text).ok()?;
    let data = &message["data"];
    let named = |from: &Value| Some(from["devId"].as_str()?.to_owned());
    match message["protocol"].as_u64()? {
        4 => {
            let read = |one: &Value| {
                let value = one.get("value")?.clone();
                let code = one["code"].as_str().map(str::to_owned);
                let point = || one["dpId"].as_u64().or_else(|| one["dpId"].as_str()?.parse().ok());
                match code {
                    Some(code) => Some(Said::Code(code, value)),
                    None => Some(Said::Point(point()?, value)),
                }
            };
            Some((named(data)?, News::Values(data["status"].as_array()?.iter().filter_map(read).collect())))
        }
        20 => {
            let about = &data["bizData"];
            let news = match data["bizCode"].as_str()? {
                "online" => News::Online(true),
                "offline" => News::Online(false),
                "nameUpdate" => News::Named(about["name"].as_str()?.to_owned()),
                "bindUser" | "delete" => News::Moved,
                _ => return None,
            };
            Some((named(about)?, news))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_read() {
        let text = r#"{"protocol":4,"data":{"devId":"a1","status":[{"dpId":1,"t":5,"value":true},
            {"code":"cur_power","value":12},{"dpId":2}]}}"#;
        let said = vec![Said::Point(1, json!(true)), Said::Code("cur_power".into(), json!(12))];
        assert_eq!(read(text), Some(("a1".into(), News::Values(said))));
        let other = |code: &str| {
            read(
                &json!({"protocol": 20, "data": {"bizCode": code, "bizData": {"devId": "a1", "name": "B"}}})
                    .to_string(),
            )
        };
        assert_eq!(other("offline"), Some(("a1".into(), News::Online(false))));
        assert_eq!(other("nameUpdate"), Some(("a1".into(), News::Named("B".into()))));
        assert_eq!(other("delete"), Some(("a1".into(), News::Moved)));
        assert_eq!(other("dpNameUpdate"), None);
        assert_eq!(read("bonjour"), None);
    }
}
