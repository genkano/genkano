//! Affiche les appareils d'un Zigbee2MQTT et leurs changements.
//!
//! `cargo run -p rusty-home-zigbee --example ecouter -- [courtier]`
//!
//! Si le courtier demande un compte, le lire dans `MQTT_USERNAME` et `MQTT_PASSWORD`.

use rusty_home_zigbee::{Config, Credentials, Update, connect};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let mut config = Config::new(std::env::args().nth(1).unwrap_or_else(|| "localhost".into()));
    config.client_id = "rusty-home-ecouter".into();
    if let (Ok(username), Ok(password)) = (std::env::var("MQTT_USERNAME"), std::env::var("MQTT_PASSWORD")) {
        config.credentials = Some(Credentials { username, password });
    }
    let (_zigbee, mut updates) = connect(config);
    while let Some(update) = updates.recv().await {
        match update {
            Update::Online(true) => println!("Zigbee2MQTT est en ligne"),
            Update::Online(false) => println!("Zigbee2MQTT est hors ligne"),
            Update::Devices(devices) => {
                println!("{} appareils", devices.len());
                for device in devices {
                    println!("  {} ({}) : {:?}", device.name, device.id, device.capabilities);
                }
            }
            Update::Network(network) => println!("{} appareils dans le réseau", network.nodes.len()),
            Update::Event(event) => println!("{} : {:?}", event.device, event.kind),
        }
    }
}
