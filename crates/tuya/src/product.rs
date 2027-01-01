//! Ce que sait faire un produit, dans les mots de Tuya. Tous les appareils du même
//! produit le partagent.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Un nombre plus précis n'existe pas dans une maison.
const MAX_SCALE: u32 = 6;

/// La nature d'une valeur, et ses bornes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Switch,
    /// Un nombre entier, divisé par dix autant de fois que `scale`.
    Number {
        min: i64,
        max: i64,
        scale: u32,
        step: i64,
        unit: String,
    },
    Choice(Vec<String>),
    /// La plus grande saturation et la plus grande luminosité d'une couleur, si elles
    /// sont données, et si elle s'écrit en JSON.
    Color {
        most: Option<(i64, i64)>,
        json: bool,
    },
    Text,
}

/// Une valeur d'un produit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Spec {
    pub(crate) kind: Kind,
    /// Elle se commande.
    pub(crate) written: bool,
}

/// Comment lire un changement annoncé sous un numéro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Point {
    /// Le nom de la valeur.
    pub(crate) code: String,
    /// La valeur qui correspond à chaque choix de l'appareil.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) choices: BTreeMap<String, Value>,
}

/// Un produit, une fois ses trois réponses reçues.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Product {
    pub(crate) specs: BTreeMap<String, Spec>,
    /// Vide si le service annonce ses changements par leur nom.
    pub(crate) points: BTreeMap<u64, Point>,
}

/// Une petite réponse écrite dans un texte.
fn inner(value: &Value) -> Value {
    value.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
}

impl Kind {
    fn read(code: &str, kind: &str, values: &Value) -> Option<Self> {
        let number = |value: &Value| value.as_i64().or_else(|| value.as_str()?.parse().ok());
        let kind = match kind.to_ascii_lowercase().as_str() {
            "boolean" | "bool" => Self::Switch,
            "integer" | "value" => {
                let (min, max) = (number(&values["min"])?, number(&values["max"])?);
                let scale = u32::try_from(number(&values["scale"]).unwrap_or(0)).ok()?;
                let step = number(&values["step"]).unwrap_or(1).max(1);
                let unit = values["unit"].as_str().unwrap_or_default().trim().to_owned();
                // Un nombre sans étendue ne se ramène à aucune autre.
                if min >= max || scale > MAX_SCALE {
                    return None;
                }
                Self::Number { min, max, scale, step, unit }
            }
            "enum" => {
                let range = values["range"].as_array()?;
                Self::Choice(range.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            }
            "json" | "string" if code.starts_with("colour_data") => {
                let most = |part: &str| number(&values[part]["max"]).filter(|most| *most > 0);
                Self::Color { most: most("s").zip(most("v")), json: kind.eq_ignore_ascii_case("json") }
            }
            _ => Self::Text,
        };
        Some(kind)
    }
}

impl Product {
    /// Lit ce que le produit sait dire et faire.
    pub(crate) fn specify(&mut self, answer: &Value) {
        for (list, written) in [("status", false), ("functions", true)] {
            for raw in answer[list].as_array().into_iter().flatten() {
                let Some(code) = raw["code"].as_str().filter(|code| crate::device::is_useful(code)) else { continue };
                let values = if raw["values"].is_object() { raw["values"].clone() } else { inner(&raw["values"]) };
                let Some(kind) = Kind::read(code, raw["type"].as_str().unwrap_or_default(), &values) else { continue };
                self.specs.insert(code.to_owned(), Spec { kind, written });
            }
        }
    }

    /// Lit les numéros des valeurs. Un seul numéro inconnu de l'appareil suffit pour
    /// que le service annonce tout par son nom.
    pub(crate) fn number(&mut self, answer: &Value) {
        let all = answer["dpStatusRelationDTOS"].as_array().map(Vec::as_slice).unwrap_or_default();
        if all.iter().any(|raw| raw["supportLocal"] != Value::Bool(true)) {
            return;
        }
        let read = |raw: &Value| {
            let format = inner(&raw["statusFormat"]);
            let code = format.as_object().and_then(|format| format.keys().next().cloned());
            let code = code.or_else(|| raw["statusCode"].as_str().map(str::to_owned))?;
            let choices = raw["enumMappingMap"].as_object().filter(|_| raw["valueConvert"] == "enum");
            let choices = choices.into_iter().flatten().map(|(key, to)| (key.clone(), to["value"].clone()));
            Some((raw["dpId"].as_u64()?, Point { code, choices: choices.collect() }))
        };
        self.points = all.iter().filter_map(read).filter(|(_, point)| crate::device::is_useful(&point.code)).collect();
    }

    pub(crate) fn kind(&self, code: &str) -> Option<&Kind> {
        self.specs.get(code).map(|spec| &spec.kind)
    }

    /// Cette valeur se commande.
    pub(crate) fn writes(&self, code: &str) -> bool {
        self.specs.get(code).is_some_and(|spec| spec.written)
    }
}

impl Point {
    /// Le nom et la valeur d'un changement. Une valeur vide ne dit rien.
    pub(crate) fn read(&self, value: &Value) -> Option<(String, Value)> {
        if value.is_null() || *value == "" {
            return None;
        }
        if self.choices.is_empty() {
            return Some((self.code.clone(), value.clone()));
        }
        let key = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        let found = self.choices.get(&key).or_else(|| self.choices.get(&key.to_lowercase()))?;
        Some((self.code.clone(), found.clone()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_product_is_read_as_tuya_writes_it() {
        let mut product = Product::default();
        product.specify(&json!({
            "functions": [
                {"code": "switch_1", "type": "Boolean", "values": "{}"},
                {"code": "countdown_1", "type": "Integer", "values": "{\"min\":0,\"max\":86400}"},
            ],
            "status": [
                {"code": "switch_1", "type": "Boolean", "values": "{}"},
                {"code": "cur_power", "type": "Integer",
                    "values": "{\"unit\":\"W\",\"min\":0,\"max\":50000,\"scale\":1,\"step\":1}"},
                {"code": "temp_current", "type": "Integer", "values": "{\"min\":5,\"max\":5}"},
            ],
        }));
        assert!(product.writes("switch_1") && !product.writes("cur_power"));
        let power = Kind::Number { min: 0, max: 50_000, scale: 1, step: 1, unit: "W".into() };
        assert_eq!(product.kind("cur_power"), Some(&power));
        // Un nombre sans étendue et ce que la maison n'utilise pas sont oubliés.
        assert_eq!(product.specs.len(), 2);

        let relation = |id: u64, code: &str, local: bool| {
            json!({"dpId": id, "statusCode": code, "statusFormat": format!("{{\"{code}\":\"$\"}}"),
                "valueConvert": "default", "supportLocal": local, "enumMappingMap": {}})
        };
        let mut mode = relation(21, "work_mode", true);
        mode["valueConvert"] = "enum".into();
        mode["enumMappingMap"] = json!({"0": {"code": "work_mode", "value": "white"}});
        product.number(&json!({"dpStatusRelationDTOS": [relation(1, "switch_1", true), mode]}));
        assert_eq!(product.points[&1].read(&json!(true)), Some(("switch_1".into(), json!(true))));
        assert_eq!(product.points[&21].read(&json!(0)), Some(("work_mode".into(), json!("white"))));
        assert_eq!(product.points[&21].read(&json!("7")), None);
        assert_eq!(product.points[&1].read(&json!("")), None);

        let mut named = Product::default();
        named.number(&json!({"dpStatusRelationDTOS": [relation(1, "switch_1", true), relation(2, "switch_2", false)]}));
        assert!(named.points.is_empty());
    }
}
