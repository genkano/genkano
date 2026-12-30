//! Les écrans des extensions livrées, dans la maison simulée.
#![allow(clippy::unwrap_used)]

mod support;

use serde_json::{Value, json};
use support::{Folder, http, open, read, shipped, start_server_with, wait_for};

#[tokio::test]
#[ignore = "demande la cible wasm32-wasip2"]
async fn shipped_screens_show_the_past_of_the_home() {
    let folder = Folder::new("ecrans");
    let shipped = shipped();
    let (_server, url, _) = start_server_with(&["--extensions", shipped.to_str().unwrap()], &folder, false);
    let mut socket = open(&url, "").await.unwrap();
    let ready = |message: &Value| message["screens"].as_array().is_some_and(|screens| screens.len() == 2);
    let screens = wait_for(&mut socket, ready).await["screens"].clone();
    assert_eq!(screens[0]["extension"], "energy");
    assert_eq!((&screens[1]["title"], &screens[1]["shipped"]), (&json!("Historique"), &json!(true)));

    let week = read(&url, "extensions/energy/screens/energy?zone=America/Toronto&span=week&back=1", "").await;
    assert_eq!(week["controls"][1]["title"], "La semaine dernière");
    let bars = week["sections"][0]["contents"][1]["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 7);
    assert!(bars.iter().all(|bar| bar["value"].as_i64().unwrap() > 0));
    // Les barres et le classement racontent la même énergie.
    let sum = |list: &Value| list.as_array().unwrap().iter().map(|one| one["value"].as_i64().unwrap()).sum::<i64>();
    let [bars, shares] = [("bars", 0, 1), ("shares", 1, 0)]
        .map(|(kind, section, content)| sum(&week["sections"][section]["contents"][content][kind]));
    assert_eq!(bars, shares);

    let page = read(&url, "extensions/history/screens/history?zone=UTC&measure=humidity", "").await;
    let sections = page["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 4);
    assert!(sections.iter().all(|section| section["contents"][0]["points"].as_array().unwrap().len() > 200));
    // Une courbe retirée ne revient pas.
    let fewer = &sections[0]["controls"][0]["settings"]["humidity"];
    let kept = fewer.as_str().unwrap().replace('\n', "%0A");
    let path = format!("extensions/history/screens/history?measure=humidity&humidity={kept}");
    assert_eq!(read(&url, &path, "").await["sections"].as_array().unwrap().len(), 3);

    // Une extension arrêtée emporte son écran.
    let listed = read(&url, "extensions", "").await;
    let energy = listed.as_array().unwrap().iter().find(|one| one["id"] == "energy").unwrap();
    let choice = json!({"permissions": energy["permissions"], "devices": "all", "enabled": false});
    assert_eq!(http(&url, "PUT", "extensions/energy", "", &choice).await.0, 200);
    wait_for(&mut socket, |message| message["screens"].as_array().is_some_and(|screens| screens.len() == 1)).await;
    assert_eq!(http(&url, "GET", "extensions/energy/screens/energy", "", &json!(null)).await.0, 404);
}
