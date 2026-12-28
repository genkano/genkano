//! La santé d'un appareil du réseau : son silence, sa pile et son lien radio.

use rusty_home_model::Percent;
use serde::Serialize;
use serde_json::{Map, Value};

/// Sans contrôle par Zigbee2MQTT, un appareil est muet après ce silence. C'est
/// son délai habituel pour un appareil sur pile : beaucoup ne parlent qu'une
/// fois par jour.
const SILENCE_MS: u64 = 25 * 60 * 60 * 1000;
/// Une pile est faible sous le premier seuil et ne l'est plus au-dessus du second.
const BATTERY: (f64, f64) = (15.0, 20.0);
/// La même règle pour le lien, dont la qualité va de 0 à 255.
const LINK: (f64, f64) = (40.0, 55.0);
/// Le poids d'un nouveau message dans la qualité moyenne du lien.
const LINK_WEIGHT: f64 = 0.2;

/// La santé d'un appareil physique.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Health {
    /// L'appareil ne donne plus signe de vie.
    pub silent: bool,
    /// Le dernier message d'un appareil muet, en millisecondes depuis l'époque
    /// Unix. Absent s'il n'a rien envoyé depuis le démarrage.
    pub last_heard_ms: Option<u64>,
    /// La charge de sa pile, s'il en a une et qu'il la mesure.
    pub battery: Option<Percent>,
    /// La pile est à changer.
    pub weak_battery: bool,
    /// Le lien radio risque de se couper.
    pub weak_link: bool,
}

/// Suit la santé d'un appareil, message après message.
#[derive(Default)]
pub(crate) struct Watch {
    /// Le début de la surveillance : avant, un silence ne prouve rien.
    since_ms: u64,
    heard_ms: Option<u64>,
    battery: Option<Percent>,
    weak_battery: bool,
    link: Option<f64>,
    weak_link: bool,
}

impl Watch {
    /// Recommence à compter le silence, à l'arrivée de l'appareil ou après une
    /// coupure de Zigbee2MQTT.
    pub fn restart(&mut self, now_ms: u64) {
        self.since_ms = now_ms;
    }

    /// Lit les valeurs d'un message. Un message gardé par le courtier ne
    /// prouve pas que l'appareil vient de parler.
    pub fn read(&mut self, payload: &Map<String, Value>, retained: bool, now_ms: u64) {
        if !retained {
            self.heard_ms = Some(now_ms);
        }
        let number = |name| payload.get(name).and_then(Value::as_f64);
        if let Some(level) = number("battery").filter(|level| (0.0..=100.0).contains(level)) {
            self.battery = Percent::try_from(level.round() as i64).ok();
            self.weak_battery = weak(self.weak_battery, level, BATTERY);
        }
        // Quand l'appareil le dit lui-même, il connaît mieux sa pile.
        if let Some(low) = payload.get("battery_low").and_then(Value::as_bool) {
            self.weak_battery = low || (self.weak_battery && self.battery.is_some());
        }
        if let Some(quality) = number("linkquality").filter(|_| !retained) {
            let link = self.link.map_or(quality, |link| link + LINK_WEIGHT * (quality - link));
            self.link = Some(link);
            self.weak_link = weak(self.weak_link, link, LINK);
        }
    }

    /// La santé actuelle. `checked` est la réponse de Zigbee2MQTT, s'il
    /// contrôle lui-même la présence de l'appareil.
    pub fn health(&self, checked: Option<bool>, now_ms: u64) -> Health {
        let last_ms = self.heard_ms.map_or(self.since_ms, |heard| heard.max(self.since_ms));
        let silent = match checked {
            Some(online) => !online,
            None => now_ms.saturating_sub(last_ms) >= SILENCE_MS,
        };
        Health {
            silent,
            last_heard_ms: self.heard_ms.filter(|_| silent),
            battery: self.battery,
            weak_battery: self.weak_battery,
            weak_link: self.weak_link,
        }
    }
}

/// Deux seuils évitent une alerte qui clignote autour d'une limite.
fn weak(was_weak: bool, value: f64, (enter, leave): (f64, f64)) -> bool {
    value <= if was_weak { leave } else { enter }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(watch: &mut Watch, payload: &Value, now_ms: u64) -> Health {
        watch.read(payload.as_object().unwrap(), false, now_ms);
        watch.health(None, now_ms)
    }

    #[test]
    fn a_battery_alert_does_not_flicker() {
        let mut watch = Watch::default();
        let mut weak = |level: f64| read(&mut watch, &json!({ "battery": level }), 0).weak_battery;
        assert_eq!([16.0, 15.0, 18.0, 21.0, 18.0].map(&mut weak), [false, true, true, false, false]);
    }

    #[test]
    fn a_device_can_report_its_low_battery_itself() {
        let mut watch = Watch::default();
        assert!(read(&mut watch, &json!({"battery_low": true}), 0).weak_battery);
        assert!(!read(&mut watch, &json!({"battery_low": false}), 0).weak_battery);
        assert!(read(&mut watch, &json!({"battery": 5, "battery_low": false}), 0).weak_battery);
        assert_eq!(read(&mut watch, &json!({"battery": null}), 0).battery, Some(Percent::new(5).unwrap()));
    }

    #[test]
    fn one_bad_message_does_not_make_a_weak_link() {
        let mut watch = Watch::default();
        let mut weak = |quality: u8| read(&mut watch, &json!({ "linkquality": quality }), 0).weak_link;
        assert!(!weak(120));
        assert!(!weak(5));
        assert!((0..20).any(|_| weak(20)));
        assert!(weak(60));
        assert!((0..20).any(|_| !weak(150)));
    }

    #[test]
    fn silence_counts_from_the_last_message() {
        let mut watch = Watch::default();
        watch.restart(1000);
        assert!(!watch.health(None, SILENCE_MS).silent);
        let health = watch.health(None, SILENCE_MS + 1000);
        assert_eq!((health.silent, health.last_heard_ms), (true, None));
        watch.read(&Map::new(), true, 5000);
        assert!(watch.health(None, SILENCE_MS + 1000).silent);
        assert!(!read(&mut watch, &json!({}), 5000).silent);
        assert_eq!(watch.health(None, SILENCE_MS + 5000).last_heard_ms, Some(5000));
        // Le contrôle de Zigbee2MQTT passe avant notre délai.
        assert!(!watch.health(Some(true), SILENCE_MS + 5000).silent);
        assert_eq!(watch.health(Some(false), 6000).last_heard_ms, Some(5000));
    }
}
