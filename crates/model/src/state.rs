use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Celsius, Color, Lux, Mired, Percent, Watts};

/// Ce qu'un appareil sait faire ou mesurer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Allumer et éteindre.
    Power,
    /// Régler la luminosité.
    Brightness,
    /// Régler la température de couleur.
    ColorTemperature,
    /// Régler la couleur.
    Color,
    /// Ouvrir et fermer un volet.
    CoverPosition,
    /// Régler une consigne de chauffage.
    TargetTemperature,
    /// Choisir le mode de chauffage.
    HeatingMode,
    /// Verrouiller.
    Lock,
    /// Lancer la lecture et la mettre en pause.
    Playing,
    /// Régler le volume du son.
    Volume,
    /// Lancer un aspirateur, le mettre en pause et le renvoyer à sa base.
    Vacuum,
    /// Savoir si le radiateur chauffe en ce moment.
    Heating,
    /// Détecter un pêne bloqué.
    LockJammed,
    /// Mesurer la température.
    Temperature,
    /// Mesurer l'humidité.
    Humidity,
    /// Détecter une présence.
    Occupancy,
    /// Détecter l'ouverture d'une porte ou d'une fenêtre.
    Contact,
    /// Détecter de la fumée.
    Smoke,
    /// Détecter du monoxyde de carbone.
    CarbonMonoxide,
    /// Détecter une fuite d'eau.
    WaterLeak,
    /// Mesurer l'éclairement.
    Illuminance,
    /// Mesurer la puissance consommée.
    Consumption,
    /// Mesurer la charge de la pile.
    Battery,
}

/// Le mode d'un chauffage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeatingMode {
    /// Arrêté. L'appareil garde souvent une protection contre le gel.
    Off,
    /// Suit le programme de l'appareil.
    Auto,
    /// Suit la consigne.
    Heat,
}

/// Ce que fait un aspirateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vacuum {
    /// Sur sa base.
    Docked,
    /// Fait le ménage.
    Cleaning,
    /// À l'arrêt, loin de sa base.
    Paused,
    /// Rentre à sa base.
    Returning,
    /// Attend de l'aide : coincé, bac plein ou autre panne.
    Stuck,
}

/// La valeur d'une capacité. Chaque variante correspond à une [`Capability`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "capability", content = "value", rename_all = "snake_case")]
pub enum State {
    /// `true` si l'appareil est allumé.
    Power(bool),
    /// Luminosité.
    Brightness(Percent),
    /// Température de couleur.
    ColorTemperature(Mired),
    /// Couleur. Elle reste connue pendant que la lampe éclaire en blanc.
    Color(Color),
    /// Ouverture du volet : 0 est fermé, 100 est ouvert.
    CoverPosition(Percent),
    /// Consigne de chauffage.
    TargetTemperature(Celsius),
    /// Mode de chauffage.
    HeatingMode(HeatingMode),
    /// `true` si la serrure est verrouillée.
    Lock(bool),
    /// `true` si l'appareil joue quelque chose, `false` en pause ou à l'arrêt.
    Playing(bool),
    /// Volume du son.
    Volume(Percent),
    /// Ce que fait l'aspirateur.
    Vacuum(Vacuum),
    /// `true` si le radiateur chauffe en ce moment.
    Heating(bool),
    /// `true` si le pêne est bloqué entre deux positions.
    LockJammed(bool),
    /// Température mesurée.
    Temperature(Celsius),
    /// Humidité relative.
    Humidity(Percent),
    /// `true` si quelqu'un est présent.
    Occupancy(bool),
    /// `true` si la porte ou la fenêtre est ouverte.
    Contact(bool),
    /// `true` s'il y a de la fumée.
    Smoke(bool),
    /// `true` s'il y a du monoxyde de carbone.
    CarbonMonoxide(bool),
    /// `true` s'il y a de l'eau.
    WaterLeak(bool),
    /// Éclairement.
    Illuminance(Lux),
    /// Puissance consommée.
    Consumption(Watts),
    /// Charge de la pile.
    Battery(Percent),
}

impl State {
    /// La capacité que cette valeur décrit.
    pub fn capability(self) -> Capability {
        match self {
            Self::Power(_) => Capability::Power,
            Self::Brightness(_) => Capability::Brightness,
            Self::ColorTemperature(_) => Capability::ColorTemperature,
            Self::Color(_) => Capability::Color,
            Self::CoverPosition(_) => Capability::CoverPosition,
            Self::TargetTemperature(_) => Capability::TargetTemperature,
            Self::HeatingMode(_) => Capability::HeatingMode,
            Self::Lock(_) => Capability::Lock,
            Self::Playing(_) => Capability::Playing,
            Self::Volume(_) => Capability::Volume,
            Self::Vacuum(_) => Capability::Vacuum,
            Self::Heating(_) => Capability::Heating,
            Self::LockJammed(_) => Capability::LockJammed,
            Self::Temperature(_) => Capability::Temperature,
            Self::Humidity(_) => Capability::Humidity,
            Self::Occupancy(_) => Capability::Occupancy,
            Self::Contact(_) => Capability::Contact,
            Self::Smoke(_) => Capability::Smoke,
            Self::CarbonMonoxide(_) => Capability::CarbonMonoxide,
            Self::WaterLeak(_) => Capability::WaterLeak,
            Self::Illuminance(_) => Capability::Illuminance,
            Self::Consumption(_) => Capability::Consumption,
            Self::Battery(_) => Capability::Battery,
        }
    }
}

/// L'appareil n'a pas cette capacité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("l'appareil n'a pas la capacité {0:?}")]
pub struct UnsupportedCapability(pub Capability);

/// Les dernières valeurs connues d'un appareil, une par capacité au plus.
///
/// Une capacité absente n'a pas encore été rapportée par l'appareil.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceStates(BTreeMap<Capability, State>);

impl DeviceStates {
    /// Enregistre une valeur et indique si elle a changé.
    pub fn set(&mut self, state: State) -> bool {
        self.0.insert(state.capability(), state) != Some(state)
    }

    /// La dernière valeur connue.
    pub fn get(&self, capability: Capability) -> Option<State> {
        self.0.get(&capability).copied()
    }

    /// Toutes les valeurs connues.
    pub fn iter(&self) -> impl Iterator<Item = State> + '_ {
        self.0.values().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_reports_real_changes_only() {
        let mut states = DeviceStates::default();
        assert!(states.set(State::Power(true)));
        assert!(!states.set(State::Power(true)));
        assert!(states.set(State::Power(false)));
        assert_eq!(states.get(Capability::Power), Some(State::Power(false)));
        assert_eq!(states.get(Capability::Battery), None);
        assert_eq!(states.iter().count(), 1);
    }

    #[test]
    fn json_names_the_capability() {
        let json = serde_json::to_string(&State::Temperature(Celsius::new(214).unwrap())).unwrap();
        assert_eq!(json, r#"{"capability":"temperature","value":214}"#);
    }
}
