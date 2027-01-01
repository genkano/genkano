//! Le plan qu'une extension dessine pour un de ses appareils, comme celui d'un aspirateur.
//! Genkano le montre sans savoir d'où il vient. Ce n'est pas le plan de la maison.

use std::collections::BTreeMap;

use genkano_model::DeviceId;
use serde::{Serialize, Serializer};
use thiserror::Error;

use crate::controls::{MAX_ID, MAX_NAME, is_text};

const MAX_SIDE: u32 = 100_000;
const MAX_ZONES: usize = 100;
/// Tous les coins d'un plan. Au-delà, un téléphone peine à le dessiner.
const MAX_POINTS: usize = 5_000;
const MAX_MARKS: usize = 10;

/// Un endroit du plan, depuis son coin en haut à gauche. Écrit `[x, y]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// Vers la droite.
    pub x: u32,
    /// Vers le bas.
    pub y: u32,
}

impl Serialize for Point {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.x, self.y).serialize(serializer)
    }
}

/// Une partie du plan, comme une pièce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Zone {
    /// Son nom, à écrire dessus.
    pub name: String,
    /// Ses contours fermés. Ce qui est entouré deux fois est un trou.
    pub outline: Vec<Vec<Point>>,
    /// L'interrupteur de l'appareil qui la choisit, pour la toucher sur le plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
}

/// Ce qu'un repère montre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sign {
    /// L'appareil lui-même.
    Device,
    /// Sa base.
    Base,
}

/// Un repère posé sur le plan, qui peut bouger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Mark {
    /// Ce qu'il montre.
    pub sign: Sign,
    /// Où il se trouve.
    pub at: Point,
    /// Vers où il regarde, en degrés depuis le haut, dans le sens des aiguilles d'une montre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<u16>,
}

/// Un plan et ses repères.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Map {
    width: u32,
    height: u32,
    zones: Vec<Zone>,
    marks: Vec<Mark>,
}

/// Le plan de chaque appareil qui en a un.
pub type Maps = BTreeMap<DeviceId, Map>;

/// Ce plan est trop grand ou mal dessiné.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("ce plan est mal dessiné")]
pub struct InvalidMap;

impl Map {
    /// Vérifie un plan. Il n'a encore aucun repère.
    pub fn new(width: u32, height: u32, zones: Vec<Zone>) -> Result<Self, InvalidMap> {
        let map = Self { width, height, zones, marks: Vec::new() };
        let corners = map.zones.iter().flat_map(|zone| &zone.outline).map(Vec::len).sum::<usize>();
        let is_drawn = |zone: &Zone| {
            is_text(&zone.name, MAX_NAME)
                && zone.control.as_ref().is_none_or(|control| is_text(control, MAX_ID))
                && !zone.outline.is_empty()
                && zone.outline.iter().all(|ring| ring.len() >= 3 && ring.iter().all(|&point| map.holds(point)))
        };
        let valid = [width, height].iter().all(|side| (1..=MAX_SIDE).contains(side))
            && (1..=MAX_ZONES).contains(&map.zones.len())
            && corners <= MAX_POINTS
            && map.zones.iter().all(is_drawn);
        if valid { Ok(map) } else { Err(InvalidMap) }
    }

    fn holds(&self, Point { x, y }: Point) -> bool {
        x <= self.width && y <= self.height
    }

    /// Ses repères.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Remplace les repères, sans ceux qui sortent du plan. Rend vrai s'ils changent.
    pub fn place(&mut self, mut marks: Vec<Mark>) -> bool {
        marks.retain(|mark| self.holds(mark.at) && mark.heading.is_none_or(|heading| heading < 360));
        marks.truncate(MAX_MARKS);
        let changed = self.marks != marks;
        self.marks = marks;
        changed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn square(side: u32) -> Vec<Point> {
        [(0, 0), (side, 0), (side, side), (0, side)].map(|(x, y)| Point { x, y }).into()
    }

    fn zone(outline: Vec<Vec<Point>>) -> Zone {
        Zone { name: "Cuisine".into(), outline, control: Some("room-3".into()) }
    }

    #[test]
    fn a_map_is_checked() {
        let map = |zones| Map::new(100, 50, zones);
        assert!(map(vec![zone(vec![square(50)])]).is_ok());
        let nameless = Zone { name: " ".into(), ..zone(vec![square(50)]) };
        let long = vec![Point { x: 1, y: 1 }; MAX_POINTS + 1];
        for wrong in [
            vec![],
            vec![nameless],
            vec![zone(vec![])],
            vec![zone(vec![square(50)[..2].to_vec()])],
            vec![zone(vec![square(51)])],
            vec![zone(vec![long])],
            vec![zone(vec![square(50)]); MAX_ZONES + 1],
        ] {
            assert_eq!(map(wrong), Err(InvalidMap));
        }
        assert!(Map::new(0, 50, vec![zone(vec![square(0)])]).is_err());
        assert!(Map::new(MAX_SIDE + 1, 50, vec![zone(vec![square(50)])]).is_err());
    }

    #[test]
    fn marks_stay_on_the_map() {
        let mut map = Map::new(100, 50, vec![zone(vec![square(50)])]).unwrap();
        let mark = |x, heading| Mark { sign: Sign::Device, at: Point { x, y: 50 }, heading };
        assert!(map.place(vec![mark(100, Some(90)), mark(101, None), mark(5, Some(360))]));
        assert!(!map.place(vec![mark(100, Some(90))]));
        assert_eq!(
            json!(map),
            json!({
                "width": 100, "height": 50,
                "zones": [{"name": "Cuisine", "outline": [[[0, 0], [50, 0], [50, 50], [0, 50]]], "control": "room-3"}],
                "marks": [{"sign": "device", "at": [100, 50], "heading": 90}],
            })
        );
        assert!(map.place(Vec::new()));
    }
}
