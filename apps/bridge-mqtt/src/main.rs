use std::sync::Arc;
use std::time::Duration;

use bridge_mqtt_node::{
    CardBackend, Config, LoggingFrontend, MockCardBackend, Node, QmiCardBackend,
};
use bridge_mqtt_protocol::{Capability, ControlAction};
use clap::Parser;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Parser)]
#[command(name = "bridge-mqtt", about = "Regional peer-to-peer SIM bridge node")]
struct Args {
    #[arg(short, long, default_value = "config.toml")]
    config: String,
    /// Override frontend.auto_bind from the config file.
    #[arg(long)]
    auto: bool,
}

#[derive(Deserialize)]
struct AppConfig {
    region: String,
    node_id: String,
    secret: String,
    broker: BrokerConfig,
    frontend: FrontendConfig,
    card: Option<CardConfig>,
}

#[derive(Deserialize)]
struct BrokerConfig {
    host: String,
    port: u16,
    tls: bool,
    username: Option<String>,
    password: Option<String>,
    keep_alive_secs: Option<u64>,
}

#[derive(Deserialize)]
struct FrontendConfig {
    capabilities: Vec<Capability>,
    auto_bind: Option<bool>,
}

#[derive(Deserialize)]
struct CardConfig {
    kind: String,
    #[serde(default)]
    qmicli: String,
    #[serde(default)]
    lib_path: String,
    #[serde(default = "default_slot")]
    slot: i32,
    #[serde(default = "default_channel")]
    channel: i32,
    #[serde(default)]
    aid: String,
}

fn default_slot() -> i32 {
    2
}
fn default_channel() -> i32 {
    1
}

fn parse_action(value: &str) -> Option<ControlAction> {
    match value.to_ascii_lowercase().as_str() {
        "reset" => Some(ControlAction::Reset),
        "power_on" | "poweron" => Some(ControlAction::PowerOn),
        "power_off" | "poweroff" => Some(ControlAction::PowerOff),
        "connect" => Some(ControlAction::Connect),
        "disconnect" => Some(ControlAction::Disconnect),
        "atr" | "transfer_atr" => Some(ControlAction::TransferAtr),
        "status" => Some(ControlAction::Status),
        _ => None,
    }
}

fn build_card(config: Option<CardConfig>) -> Result<Option<Arc<dyn CardBackend>>, String> {
    let Some(config) = config else {
        return Ok(None);
    };
    match config.kind.as_str() {
        "mock" => Ok(Some(Arc::new(MockCardBackend::new(
            config.slot,
            config.channel,
        )))),
        "qmi" => Ok(Some(Arc::new(QmiCardBackend::new(
            config.qmicli,
            config.lib_path,
            config.slot,
            config.channel,
            config.aid,
        )))),
        other => Err(format!("unknown card backend: {other}")),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let args = Args::parse();
    let text = std::fs::read_to_string(&args.config)?;
    let config: AppConfig = toml::from_str(&text)?;

    let secret = std::env::var("MQTT_BRIDGE_SECRET").unwrap_or(config.secret);
    let username = std::env::var("MQTT_USERNAME")
        .ok()
        .or(config.broker.username);
    let password = std::env::var("MQTT_PASSWORD")
        .ok()
        .or(config.broker.password);

    let runtime_config = Config {
        region: config.region,
        node_id: config.node_id,
        secret,
        broker_host: config.broker.host,
        broker_port: config.broker.port,
        tls: config.broker.tls,
        username,
        password,
        keep_alive_secs: config.broker.keep_alive_secs.unwrap_or(30),
    };

    let card = build_card(config.card)?;
    let frontend = Arc::new(LoggingFrontend::with_capabilities(
        config.frontend.capabilities,
    ));
    let node = Node::new(runtime_config, card, frontend)?;
    let control = node.control();

    let runner = node.clone();
    tokio::spawn(async move {
        if let Err(err) = runner.run().await {
            eprintln!("node loop failed: {err}");
        }
    });

    if args.auto || config.frontend.auto_bind.unwrap_or(false) {
        let auto_control = control.clone();
        let auto_node = node.clone();
        tokio::spawn(async move {
            loop {
                let _ = auto_control.discover().await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                let has_session = !auto_node.sessions().await.is_empty();
                if !has_session {
                    if let Some(offer) = auto_node.offers().await.into_iter().next() {
                        match auto_control
                            .open_session(&offer.peer, &offer.offer_id)
                            .await
                        {
                            Ok(session) => println!("[auto] session {session} via {}", offer.peer),
                            Err(err) => eprintln!("[auto] open failed: {err}"),
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    println!("commands: discover | offers | sessions | open <peer> <offer> | apdu <session> <hex> | ctrl <session> <action> | close <session> | quit");
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let command = parts.next().unwrap_or("");
        let result: Result<(), String> = match command {
            "discover" => control
                .discover()
                .await
                .map(|id| println!("request {id}"))
                .map_err(|e| e.to_string()),
            "offers" => {
                for offer in node.offers().await {
                    println!("{} {} {:?}", offer.peer, offer.offer_id, offer.info);
                }
                Ok(())
            }
            "sessions" => {
                for (id, info) in node.sessions().await {
                    println!("{id} peer={} state={:?}", info.peer, info.state);
                }
                Ok(())
            }
            "open" => {
                let peer = parts.next().ok_or("usage: open <peer> <offer>")?;
                let offer = parts.next().ok_or("usage: open <peer> <offer>")?;
                control
                    .open_session(peer, offer)
                    .await
                    .map(|id| println!("session {id}"))
                    .map_err(|e| e.to_string())
            }
            "apdu" => {
                let session = parts.next().ok_or("usage: apdu <session> <hex>")?;
                let hex = parts.next().ok_or("usage: apdu <session> <hex>")?;
                let bytes = hex::decode(hex).map_err(|e| format!("bad hex: {e}"))?;
                control
                    .apdu(session, &bytes)
                    .await
                    .map(|seq| println!("seq {seq}"))
                    .map_err(|e| e.to_string())
            }
            "ctrl" => {
                let session = parts.next().ok_or("usage: ctrl <session> <action>")?;
                let action = parts
                    .next()
                    .and_then(parse_action)
                    .ok_or("unknown action")?;
                control
                    .control(session, action)
                    .await
                    .map(|seq| println!("seq {seq}"))
                    .map_err(|e| e.to_string())
            }
            "close" => {
                let session = parts.next().ok_or("usage: close <session>")?;
                let reason = parts.collect::<Vec<_>>().join(" ");
                control
                    .close(session, if reason.is_empty() { "bye" } else { &reason })
                    .await
                    .map_err(|e| e.to_string())
            }
            "quit" => break,
            other => Err(format!("unknown command: {other}")),
        };
        if let Err(err) = result {
            eprintln!("error: {err}");
        }
    }
    Ok(())
}
