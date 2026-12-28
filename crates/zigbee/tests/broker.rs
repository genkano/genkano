//! Essais avec un vrai courtier Mosquitto. Ils sont ignorés par défaut :
//! `cargo test -p rusty-home-zigbee -- --ignored`, avec `mosquitto` installé.
#![allow(clippy::unwrap_used)]

use std::net::TcpListener;
use std::process::{Child, Command as Process, Stdio};
use std::time::Duration;

use rumqttc::{AsyncClient, Event as Mqtt, MqttOptions, Packet, QoS};
use rusty_home_model::{Command, CommandId, CommandStatus, DeviceId, Event, EventKind, State};
use rusty_home_zigbee::{Config, Update, connect};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const LAMP: &str = "0x0000000000000001";

struct Broker(Child);

impl Broker {
    fn start(port: u16) -> Self {
        let mut mosquitto = Process::new("mosquitto");
        mosquitto.args(["-p", &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
        Self(mosquitto.spawn().unwrap())
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Joue Zigbee2MQTT : annonce les appareils et applique les commandes de la lampe.
async fn fake_zigbee2mqtt(port: u16) {
    let mut options = MqttOptions::new("zigbee2mqtt", "127.0.0.1", port);
    options.set_max_packet_size(1 << 20, 1 << 20);
    let (client, mut events) = AsyncClient::new(options, 16);
    loop {
        match events.poll().await {
            Ok(Mqtt::Incoming(Packet::ConnAck(_))) => {
                client.subscribe(format!("zigbee2mqtt/{LAMP}/+"), QoS::AtLeastOnce).await.unwrap();
                let devices = include_str!("devices.json");
                client.publish("zigbee2mqtt/bridge/devices", QoS::AtLeastOnce, true, devices).await.unwrap();
                let online = r#"{"state":"online"}"#;
                client.publish("zigbee2mqtt/bridge/state", QoS::AtLeastOnce, true, online).await.unwrap();
            }
            Ok(Mqtt::Incoming(Packet::Publish(message))) => {
                let on = message.topic.ends_with("/set");
                let state = if on { r#"{"state":"ON"}"# } else { r#"{"state":"OFF"}"# };
                client.publish("zigbee2mqtt/salon/plafonnier", QoS::AtLeastOnce, false, state).await.unwrap();
            }
            Ok(_) => {}
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn wait_for(updates: &mut Receiver<Update>, wanted: impl Fn(&Update) -> bool) {
    let search = async { while !wanted(&updates.recv().await.unwrap()) {} };
    timeout(Duration::from_secs(20), search).await.unwrap();
}

fn power(on: bool) -> impl Fn(&Update) -> bool {
    move |update| {
        matches!(update, Update::Event(Event { device, kind: EventKind::StateChanged(State::Power(value)), .. })
            if device.as_str() == LAMP && *value == on)
    }
}

fn confirmed(wanted: u64) -> impl Fn(&Update) -> bool {
    move |update| {
        matches!(update, Update::Event(Event { kind: EventKind::CommandUpdated { id, status }, .. })
            if id.0 == wanted && *status == CommandStatus::Confirmed)
    }
}

#[tokio::test]
#[ignore = "demande mosquitto"]
async fn commands_work_before_and_after_a_broker_restart() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let broker = Broker::start(port);
    tokio::spawn(fake_zigbee2mqtt(port));
    let (zigbee, mut updates) = connect(Config { port, ..Config::new("127.0.0.1") });
    let lamp = DeviceId::new(LAMP).unwrap();

    wait_for(&mut updates, power(false)).await;
    zigbee.send(CommandId(1), lamp.clone(), Command::SetPower(true)).await.unwrap();
    wait_for(&mut updates, confirmed(1)).await;

    drop(broker);
    wait_for(&mut updates, |update| *update == Update::Online(false)).await;
    let _broker = Broker::start(port);
    wait_for(&mut updates, |update| *update == Update::Online(true)).await;
    wait_for(&mut updates, power(false)).await;
    zigbee.send(CommandId(2), lamp, Command::SetPower(true)).await.unwrap();
    wait_for(&mut updates, confirmed(2)).await;
}
