use std::collections::BTreeSet;

use rusty_home_model::{Command, DeviceId};
use serde::{Deserialize, Serialize};

use crate::definition::{Invalid, checked_name};

/// Commandes d'une scène.
const MAX_COMMANDS: usize = 500;

/// Identifie une scène.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SceneId(pub i64);

/// Un réglage d'une scène.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneCommand {
    /// L'appareil visé.
    pub device: DeviceId,
    /// L'ordre donné.
    #[serde(flatten)]
    pub command: Command,
}

/// Une ambiance : des réglages appliqués ensemble, dans l'ordre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawScene")]
pub struct Scene {
    name: String,
    commands: Vec<SceneCommand>,
}

#[derive(Deserialize)]
struct RawScene {
    name: String,
    commands: Vec<SceneCommand>,
}

impl TryFrom<RawScene> for Scene {
    type Error = Invalid;

    fn try_from(RawScene { name, commands }: RawScene) -> Result<Self, Invalid> {
        let name = checked_name(&name)?;
        if commands.is_empty() {
            return Err(Invalid::NoAction);
        }
        if commands.len() > MAX_COMMANDS {
            return Err(Invalid::TooLong);
        }
        let mut seen = BTreeSet::new();
        if commands.iter().any(|item| !seen.insert((&item.device, item.command.target_state().capability()))) {
            return Err(Invalid::Twice);
        }
        Ok(Self { name, commands })
    }
}

impl Scene {
    /// Les réglages, dans l'ordre.
    pub fn commands(&self) -> &[SceneCommand] {
        &self.commands
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_scene_sets_each_value_once() {
        let set = |command: &str, value: Value| json!({"device": "lampe", "command": command, "value": value});
        let read = |commands: Value| serde_json::from_value::<Scene>(json!({"name": "Film", "commands": commands}));
        let scene = read(json!([set("set_power", json!(true)), set("set_brightness", json!(20))])).unwrap();
        assert_eq!(scene.commands().len(), 2);
        assert_eq!(serde_json::to_value(&scene).unwrap()["commands"][1], set("set_brightness", json!(20)));
        assert!(read(json!([])).is_err());
        assert!(read(json!([set("set_power", json!(true)), set("set_power", json!(false))])).is_err());
    }
}
