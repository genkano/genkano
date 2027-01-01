//! Une interface se connecte au serveur et pilote la maison simulée.
#![allow(clippy::unwrap_used)]

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use genkano_server::{Accounts, Api, Site, Store, router, simulate};
use serde_json::{Value, json};
use support::{http, open, read, wait_for};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};

async fn start() -> String {
    start_with(None).await
}

async fn start_with(accounts: Option<Arc<Accounts>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/live", listener.local_addr().unwrap());
    let api = Api {
        hub: simulate(Site::default()).unwrap(),
        accounts,
        backups: None,
        updates: Arc::default(),
        logs: Default::default(),
        encrypted: false,
        remote: None,
    };
    let app = router(api, Path::new("absent")).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
async fn accounts_protect_the_home() {
    let accounts = Arc::new(Accounts::new(Arc::new(Store::open(":memory:".as_ref()).unwrap())).unwrap());
    let code = accounts.setup_code().await.unwrap().unwrap().to_owned();
    let url = start_with(Some(accounts)).await;
    assert!(matches!(open(&url, "").await, Err(Error::Http(response)) if response.status() == 401));

    let setup = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (status, admin) = http(&url, "POST", "setup", "", &setup).await;
    assert_eq!(status, 204);
    assert!(open(&url, &admin).await.is_ok());

    let bob = json!({"name": "Bob", "password": "autre secret", "role": "member"});
    assert_eq!(http(&url, "POST", "accounts", "", &bob).await.0, 401);
    assert_eq!(http(&url, "POST", "accounts", &admin, &bob).await.0, 201);
    let (_, member) = http(&url, "POST", "session", "", &bob).await;
    let plan = json!({"revision": 0, "floors": [], "placements": {}});
    for (method, path, body) in [
        ("PUT", "plan", &plan),
        ("POST", "accounts", &bob),
        ("GET", "accounts", &bob),
        ("PUT", "network", &json!({"open": true})),
        ("DELETE", "network/0x1", &bob),
        ("POST", "matter", &json!({"code": "34970112332"})),
        ("PUT", "matter/1", &json!({"name": "a"})),
        ("DELETE", "matter/1", &bob),
        ("POST", "automations", &bob),
        ("PUT", "automations/1", &bob),
        ("DELETE", "automations/1", &bob),
        ("POST", "scenes", &bob),
        ("PUT", "scenes/1", &bob),
        ("DELETE", "scenes/1", &bob),
        ("PUT", "place", &bob),
        ("PUT", "theme", &bob),
        ("PUT", "devices/hidden", &json!({"devices": [], "hidden": true})),
        ("PUT", "devices/a/details", &json!({"hidden": []})),
        ("GET", "extensions", &bob),
        ("POST", "extensions", &bob),
        ("PUT", "extensions/essai", &bob),
        ("DELETE", "extensions/essai", &bob),
        ("GET", "backups", &bob),
        ("GET", "logs", &bob),
        ("GET", "updates", &bob),
        ("GET", "updates/published", &bob),
        ("GET", "updates/log", &bob),
        ("POST", "updates", &json!({"wanted": "rollback"})),
        ("POST", "backups", &bob),
        ("POST", "backups/import", &bob),
        ("GET", "backups/20261230-030000-manual", &bob),
        ("DELETE", "backups/20261230-030000-manual", &bob),
        ("POST", "backups/20261230-030000-manual/restore", &bob),
    ] {
        assert_eq!(http(&url, method, path, &member, body).await.0, 403, "{method} {path}");
    }
    assert_eq!(http(&url, "DELETE", "accounts/2", &member, &json!(null)).await.0, 403);
    assert_eq!(http(&url, "PUT", "network/0x1", &admin, &json!({"name": "a"})).await.0, 404);
    assert_eq!(http(&url, "POST", "matter", &admin, &json!({"code": "34970112332"})).await.0, 404);
    assert_eq!(http(&url, "POST", "matter", &admin, &json!({"code": "123"})).await.0, 422);
    assert_eq!(http(&url, "POST", "extensions", "", &bob).await.0, 401);
    assert_eq!(http(&url, "POST", "extensions", &admin, &json!("pas une extension")).await.0, 422);
    assert_eq!(http(&url, "DELETE", "extensions/essai", &admin, &json!(null)).await.0, 404);
    for path in ["backups", "backups/20261230-030000-manual"] {
        assert_eq!(http(&url, "GET", path, "", &json!(null)).await.0, 401);
        assert_eq!(http(&url, "GET", path, &admin, &json!(null)).await.0, 404);
    }
    let hide = |device| json!({"devices": [device], "hidden": true});
    assert_eq!(http(&url, "PUT", "devices/hidden", "", &hide("absent")).await.0, 401);
    assert_eq!(http(&url, "PUT", "devices/hidden", &admin, &hide("absent")).await.0, 404);
    assert_eq!(http(&url, "PUT", "devices/a/details", "", &json!({"hidden": []})).await.0, 401);
    assert_eq!(http(&url, "PUT", "devices/absent/details", &admin, &json!({"hidden": []})).await.0, 404);
    assert_eq!(http(&url, "PUT", "devices/a/details", &admin, &json!({"hidden": ["lock"]})).await.0, 422);
    // Un bouton s'ouvre aux membres, mais seulement s'il est encore montré.
    assert_eq!(http(&url, "POST", "extensions/essai/cards/a/ok", "", &bob).await.0, 401);
    assert_eq!(http(&url, "POST", "extensions/essai/cards/a/ok", &member, &json!(null)).await.0, 404);
    assert_eq!(read(&url, "extensions", &admin).await, json!([]));
    for path in ["automations", "scenes", "place", "presence"] {
        assert_eq!(http(&url, "GET", path, "", &json!(null)).await.0, 401, "{path}");
        assert_eq!(http(&url, "GET", path, &member, &json!(null)).await.0, 200, "{path}");
    }
    assert_eq!(http(&url, "POST", "scenes/1/run", "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "POST", "scenes/1/run", &member, &json!(null)).await.0, 404);
    assert_eq!(http(&url, "POST", "automations/trial", "", &json!({})).await.0, 401);
    assert_eq!(http(&url, "POST", "automations/trial", &member, &json!({})).await.0, 403);
    assert_eq!(http(&url, "POST", "automations/trial", &admin, &json!({})).await.0, 422);
    assert_eq!(http(&url, "GET", "automations/1/traces", "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "GET", "automations/1/traces", &member, &json!(null)).await.0, 404);
    assert_eq!(http(&url, "PUT", "presence", "", &json!({"home": false})).await.0, 401);
    let history = "history?device=a&capability=temperature&period=day";
    assert_eq!(http(&url, "GET", history, "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "GET", history, &member, &json!(null)).await.0, 200);
    assert_eq!(http(&url, "GET", "history?device=a&capability=lock&period=day", &member, &json!(null)).await.0, 422);

    // Un écran d'extension demande une session, puis une extension en marche.
    assert_eq!(http(&url, "GET", "extensions/energy/screens/energy", "", &json!(null)).await.0, 401);
    assert_eq!(http(&url, "GET", "extensions/energy/screens/energy", &member, &json!(null)).await.0, 404);

    // Supprimer un compte coupe sa connexion en direct, sans toucher aux autres.
    let mut socket = open(&url, &member).await.unwrap();
    let mut other = open(&url, &admin).await.unwrap();
    assert_eq!(http(&url, "DELETE", "accounts/2", &admin, &json!(null)).await.0, 204);
    let closed = async { while matches!(socket.next().await, Some(Ok(message)) if !message.is_close()) {} };
    timeout(Duration::from_secs(5), closed).await.unwrap();
    assert!(open(&url, &member).await.is_err());
    wait_for(&mut other, |message| message["type"] == "event").await;
    assert_eq!(http(&url, "PUT", "plan", &admin, &plan).await.0, 204);
}

#[tokio::test]
async fn a_board_is_personal_until_an_admin_shares_it() {
    let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
    let accounts = Arc::new(Accounts::new(store).unwrap());
    let code = accounts.setup_code().await.unwrap().unwrap().to_owned();
    let url = start_with(Some(accounts)).await;
    let setup = json!({"code": code, "name": "Alice", "password": "mot de passe"});
    let (_, admin) = http(&url, "POST", "setup", "", &setup).await;
    let bob = json!({"name": "Bob", "password": "autre secret", "role": "member"});
    http(&url, "POST", "accounts", &admin, &bob).await;
    let (_, member) = http(&url, "POST", "session", "", &bob).await;

    let board = |shared| json!({"name": "Matin", "shared": shared, "cards": [{"card": "room", "room": "salon"}]});
    for (method, path) in [("GET", "boards"), ("POST", "boards"), ("PUT", "boards/1"), ("DELETE", "boards/1")] {
        assert_eq!(http(&url, method, path, "", &board(false)).await.0, 401, "{method} {path}");
    }
    assert_eq!(http(&url, "POST", "boards", &member, &json!({"name": "", "cards": []})).await.0, 422);
    assert_eq!(http(&url, "POST", "boards", &member, &board(true)).await.0, 403);
    assert_eq!(http(&url, "POST", "boards", &member, &board(false)).await.0, 201);
    let mine = read(&url, "boards", &member).await;
    assert_eq!(mine[0]["cards"], board(false)["cards"]);
    let own = format!("boards/{}", mine[0]["id"]);

    // Même un administrateur ne voit pas le tableau d'une autre personne.
    assert_eq!(read(&url, "boards", &admin).await, json!([]));
    assert_eq!(http(&url, "PUT", &own, &admin, &board(true)).await.0, 404);
    assert_eq!(http(&url, "DELETE", &own, &admin, &json!(null)).await.0, 404);
    assert_eq!(http(&url, "PUT", &own, &member, &board(true)).await.0, 403);

    assert_eq!(http(&url, "POST", "boards", &admin, &board(true)).await.0, 201);
    let seen = read(&url, "boards", &member).await;
    assert_eq!((seen[0]["shared"].clone(), seen[1]["shared"].clone()), (json!(true), json!(false)));
    let common = format!("boards/{}", seen[0]["id"]);
    assert_eq!(http(&url, "PUT", &common, &member, &board(true)).await.0, 403);
    assert_eq!(http(&url, "DELETE", &common, &member, &json!(null)).await.0, 403);
    assert_eq!(http(&url, "PUT", &common, &admin, &board(false)).await.0, 204);
    assert_eq!(read(&url, "boards", &member).await.as_array().unwrap().len(), 1);
    assert_eq!(http(&url, "DELETE", &own, &member, &json!(null)).await.0, 204);
    assert_eq!(read(&url, "boards", &member).await, json!([]));
}

#[tokio::test]
async fn every_interface_sees_a_command() {
    let url = start().await;
    let (mut first, _) = connect_async(&url).await.unwrap();
    let (mut second, _) = connect_async(&url).await.unwrap();
    let snapshot = wait_for(&mut first, |message| message["type"] == "snapshot").await;
    wait_for(&mut second, |message| message["type"] == "alive").await;
    let states = snapshot["states"]["salon.plafonnier"].as_array().unwrap();
    let on = states.iter().find(|state| state["capability"] == "power").unwrap()["value"].as_bool().unwrap();

    let request = json!({"device": "salon.plafonnier", "command": "set_power", "value": !on});
    first.send(Message::text(request.to_string())).await.unwrap();
    for socket in [&mut first, &mut second] {
        let is_lamp = |message: &Value| message["event"]["device"] == "salon.plafonnier";
        let changed = wait_for(socket, |message| is_lamp(message) && message["event"]["event"] == "state_changed");
        assert_eq!(changed.await["event"]["data"]["value"], !on);
        wait_for(socket, |message| is_lamp(message) && message["event"]["data"]["status"]["status"] == "confirmed")
            .await;
    }
}

#[tokio::test]
async fn every_interface_sees_a_theme() {
    let url = start().await;
    let (mut socket, _) = connect_async(&url).await.unwrap();
    let snapshot = wait_for(&mut socket, |message| message["type"] == "snapshot").await;
    assert_eq!(snapshot["theme"], json!({"hue": 285, "vividness": 100, "light": 90, "corners": "soft"}));

    let mut theme = json!({"hue": 150, "vividness": 60, "light": 70, "corners": "round"});
    assert_eq!(http(&url, "PUT", "theme", "", &theme).await.0, 204);
    let changed = wait_for(&mut socket, |message| message["type"] == "theme").await;
    assert_eq!(changed["theme"], theme);
    let (mut late, _) = connect_async(&url).await.unwrap();
    assert_eq!(wait_for(&mut late, |message| message["type"] == "snapshot").await["theme"], theme);

    theme["hue"] = json!(360);
    assert_eq!(http(&url, "PUT", "theme", "", &theme).await.0, 422);
}

#[tokio::test]
async fn an_unreadable_command_is_refused_without_closing() {
    let (mut socket, _) = connect_async(start().await).await.unwrap();
    for request in ["{", r#"{"device":"salon.plafonnier","command":"set_brightness","value":140}"#] {
        socket.send(Message::text(request)).await.unwrap();
        wait_for(&mut socket, |message| message["type"] == "rejected").await;
    }
}

#[tokio::test]
async fn another_site_cannot_connect() {
    let mut request = start().await.into_client_request().unwrap();
    request.headers_mut().insert("origin", "https://pirate.example".parse().unwrap());
    let refused = connect_async(request).await;
    assert!(matches!(refused, Err(Error::Http(response)) if response.status() == 403));
}
