//! Un aspirateur imaginaire. Ses réglages ne sont connus que de l'extension.

use genkano_kit::controls::{self, Choice, Control, Panel, Range, Reading, Shape};
use genkano_kit::maps::{self, Mark, Plan, Point, Sign, Zone};
use genkano_kit::provider::{self, Availability, Offered, Report};
use genkano_kit::{Adjustment, ControlValue, Event, Extension, extension};

const ROBOT: &str = "1";

struct Robot;

extension!(Robot, "manifest.json");

impl Extension for Robot {
    fn start() -> Result<Self, String> {
        let robot = Offered {
            id: ROBOT.into(),
            name: "Robot du salon".into(),
            capabilities: Vec::new(),
            thermostat: None,
            actions: Vec::new(),
        };
        provider::offer(&[robot]).map_err(|refusal| format!("{refusal:?}"))?;
        let panel = Panel { device: ROBOT.into(), controls: controls() };
        controls::offer(&[panel]).map_err(|refusal| format!("{refusal:?}"))?;
        provider::tell(&[Report::Available(Availability { device: ROBOT.into(), online: true })]);
        tell("suction", ControlValue::Text("quiet".into()));
        tell("edges", ControlValue::On(false));
        tell("water", ControlValue::Number(15));
        tell("dust", ControlValue::Text("Presque plein".into()));
        draw().map_err(|refusal| format!("{refusal:?}"))?;
        Ok(Self)
    }

    fn handle(&mut self, event: Event) {
        let Event::Adjusted(Adjustment { id, control, value, .. }) = event else { return };
        match (control.as_str(), value) {
            // L'appareil passe par une étape avant la valeur demandée.
            ("program", Some(ControlValue::Text(_))) => {
                let getting_ready = ControlValue::Text("ready".into());
                controls::sent(id, std::slice::from_ref(&getting_ready), Some(120));
                tell("program", getting_ready);
            }
            ("empty", None) => controls::sent(id, &[], None),
            ("reset", None) => controls::failed(id, "le robot est coincé"),
            (_, Some(value)) => {
                controls::sent(id, std::slice::from_ref(&value), None);
                // Il avance à chaque réglage.
                maps::place(ROBOT, &[seen(300)]);
                tell(&control, value);
            }
            (_, None) => controls::failed(id, "réglage inconnu"),
        }
    }
}

/// Deux pièces, dont une se choisit, et le robot dans la première.
fn draw() -> Result<(), maps::Refusal> {
    let room = |name: &str, left, control: Option<&str>| {
        let corners = [(left, 0), (left + 200, 0), (left + 200, 300), (left, 300)];
        let outline = vec![corners.map(|(x, y)| Point { x, y }).to_vec()];
        Zone { name: name.into(), outline, control: control.map(Into::into) }
    };
    let zones = vec![room("Cuisine", 0, Some("edges")), room("Entrée", 200, None)];
    maps::offer(&[Plan { device: ROBOT.into(), width: 400, height: 300, zones }])?;
    maps::place(ROBOT, &[seen(100)]);
    Ok(())
}

fn seen(x: u32) -> Mark {
    Mark { sign: Sign::Device, at: Point { x, y: 150 }, heading: Some(90) }
}

fn tell(control: &str, value: ControlValue) {
    controls::tell(&[Reading { device: ROBOT.into(), control: control.into(), value: Some(value) }]);
}

fn controls() -> Vec<Control> {
    let one =
        |id: &str, name: &str, shape| Control { id: id.into(), name: name.into(), shape, confirm: None, group: None };
    let choices = |all: &[(&str, &str)]| {
        Shape::Choice(
            all.iter()
                .map(|(value, label)| Choice { value: (*value).into(), label: (*label).into(), confirm: None })
                .collect(),
        )
    };
    let programs = [
        ("ready", "Prêt"),
        ("kitchen", "Cuisine"),
        ("hall", "Entrée"),
        ("bedrooms", "Chambres"),
        ("whole", "Toute la maison"),
    ];
    let water = Range { min: 0, max: 30, step: 5, decimals: 1, unit: Some("L/h".into()) };
    vec![
        one("suction", "Aspiration", choices(&[("quiet", "Douce"), ("normal", "Normale"), ("max", "Forte")])),
        one("program", "Programme", choices(&programs)),
        one("edges", "Nettoyer les bords", Shape::Switch),
        one("water", "Eau", Shape::Number(water)),
        one("dust", "Bac à poussière", Shape::Text),
        one("empty", "Vider le bac", Shape::Button),
        Control {
            confirm: Some("La carte de la maison sera effacée.".into()),
            ..one("reset", "Effacer la carte", Shape::Button)
        },
    ]
}
