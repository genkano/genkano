//! Le vrai programme copie sa maison, puis redémarre sur une copie.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use serde_json::json;
use support::{Folder, Running, http, open, read, wait_for};

#[tokio::test]
async fn the_program_restarts_with_the_chosen_copy() {
    let folder = Folder::new("copies");
    let mut command = Command::new(env!("CARGO_BIN_EXE_rusty-home"));
    // Aucun courtier ne répond : la maison garde quand même son plan.
    command.args(["--address", "127.0.0.1:0", "--zigbee2mqtt", "127.0.0.1:1"]);
    command.arg("--data").arg(folder.0.join("maison.db"));
    let mut server = Running(command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut lines = BufReader::new(server.0.stdout.take().unwrap()).lines().map(Result::unwrap);
    let mut after = |text: &str| {
        let line = lines.find(|line| line.contains(text)).unwrap();
        line.split_once(text).unwrap().1.to_owned()
    };
    let live = |address: String| format!("ws://{address}/api/v1/live");
    let url = live(after("http://"));
    let setup = json!({"code": after("l'interface : "), "name": "Alice", "password": "mot de passe"});
    let (_, admin) = http(&url, "POST", "setup", "", &setup).await;

    let plan = |revision: u32, name: &str| {
        let floor = json!({"id": "rez", "name": name, "width": 500, "length": 500, "rooms": []});
        json!({"revision": revision, "floors": [floor], "placements": {}})
    };
    assert_eq!(http(&url, "PUT", "plan", &admin, &plan(0, "Avant")).await.0, 204);
    assert_eq!(http(&url, "POST", "backups", &admin, &json!(null)).await.0, 201);
    assert_eq!(http(&url, "PUT", "plan", &admin, &plan(1, "Après")).await.0, 204);
    let listed = read(&url, "backups", &admin).await;
    let id = listed["backups"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(http(&url, "GET", &format!("backups/{id}"), "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "GET", "backups/..%2F..%2Fmaison", &admin, &json!(null)).await.0, 404);
    let process = server.0.id();
    assert_eq!(http(&url, "POST", &format!("backups/{id}/restore"), &admin, &json!(null)).await.0, 202);

    let url = live(after("http://"));
    assert_eq!((server.0.id(), server.0.try_wait().unwrap()), (process, None));
    // Les sessions sont fermées, le compte est revenu avec la copie.
    assert!(open(&url, &admin).await.is_err());
    let (status, admin) = http(&url, "POST", "session", "", &setup).await;
    assert_eq!(status, 204);
    let mut socket = open(&url, &admin).await.unwrap();
    let snapshot = wait_for(&mut socket, |message| message["type"] == "snapshot").await;
    assert_eq!(snapshot["home"]["floors"][0]["name"], "Avant");
    let kinds: Vec<_> = read(&url, "backups", &admin).await["backups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|known| known["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["before", "manual"]);
}
