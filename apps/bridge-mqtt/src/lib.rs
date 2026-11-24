//! Shared config, command dispatch and local control channel.

use std::fmt::Write as _;
use std::sync::Arc;

use bridge_mqtt_node::{CardBackend, Config, MockCardBackend, Node, NodeControl, RmQmiCardBackend};
use bridge_mqtt_protocol::{Capability, ControlAction};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Deserialize)]
pub struct AppConfig {
    pub node_id: String,
    pub broker: BrokerConfig,
    pub frontend: FrontendConfig,
    pub card: Option<CardConfig>,
    pub control_socket: Option<String>,
}

#[derive(Deserialize)]
pub struct BrokerConfig {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    pub keep_alive_secs: Option<u64>,
}

#[derive(Deserialize)]
pub struct FrontendConfig {
    pub capabilities: Vec<Capability>,
    pub auto_bind: Option<bool>,
}

#[derive(Deserialize)]
pub struct CardConfig {
    pub kind: String,
    #[serde(default = "default_slot")]
    pub slot: u8,
    #[serde(default = "default_channel")]
    pub channel: u8,
    #[serde(default)]
    pub aid: String,
}

fn default_slot() -> u8 {
    2
}
fn default_channel() -> u8 {
    1
}

pub fn load_config(path: &str) -> Result<AppConfig, Box<dyn std::error::Error>> {
    Ok(toml::from_str(&std::fs::read_to_string(path)?)?)
}

pub fn runtime_config(config: &AppConfig, node_id: Option<String>) -> Config {
    Config {
        node_id: node_id.unwrap_or_else(|| config.node_id.clone()),
        broker_host: config.broker.host.clone(),
        broker_port: config.broker.port,
        tls: config.broker.tls,
        username: std::env::var("MQTT_USERNAME")
            .ok()
            .or_else(|| config.broker.username.clone()),
        password: std::env::var("MQTT_PASSWORD")
            .ok()
            .or_else(|| config.broker.password.clone()),
        keep_alive_secs: config.broker.keep_alive_secs.unwrap_or(30),
    }
}

pub fn control_socket(config: &AppConfig) -> String {
    config
        .control_socket
        .clone()
        .unwrap_or_else(|| format!("/tmp/bridge-mqtt-{}.sock", config.node_id))
}

pub fn build_card(config: Option<CardConfig>) -> Result<Option<Arc<dyn CardBackend>>, String> {
    let Some(config) = config else {
        return Ok(None);
    };
    match config.kind.as_str() {
        "mock" => Ok(Some(Arc::new(MockCardBackend::new(
            config.slot as i32,
            config.channel as i32,
        )))),
        "qmi" => {
            let aid = hex::decode(&config.aid).map_err(|err| format!("bad AID: {err}"))?;
            Ok(Some(Arc::new(RmQmiCardBackend::new(
                config.slot,
                config.channel,
                &aid,
            )?)))
        }
        other => Err(format!("unknown card backend: {other}")),
    }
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

#[derive(Clone)]
pub struct Cli {
    pub node: Node,
    pub control: NodeControl,
}

impl Cli {
    pub fn new(node: Node) -> Self {
        let control = node.control();
        Self { node, control }
    }

    /// Execute one command and return its output as text.
    pub async fn execute(&self, line: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut parts = line.split_whitespace();
        let command = parts.next().unwrap_or("");
        match command {
            "discover" => {
                let id = self.control.discover().await.map_err(|e| e.to_string())?;
                let _ = writeln!(out, "request {id}");
            }
            "offers" => {
                for offer in self.node.offers().await {
                    let _ = writeln!(out, "{} {} {:?}", offer.peer, offer.offer_id, offer.info);
                }
            }
            "sessions" => {
                for (id, info) in self.node.sessions().await {
                    let _ = writeln!(out, "{id} peer={} state={:?}", info.peer, info.state);
                }
            }
            "open" => {
                let peer = parts.next().ok_or("usage: open <peer> [offer]")?;
                let offer = parts.next().unwrap_or("");
                let session = self
                    .control
                    .open_session(peer, offer)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "session {session}");
            }
            "apdu" => {
                let session = parts.next().ok_or("usage: apdu <session> <hex>")?;
                let hex = parts.next().ok_or("usage: apdu <session> <hex>")?;
                let bytes = hex::decode(hex).map_err(|e| format!("bad hex: {e}"))?;
                let seq = self
                    .control
                    .apdu(session, &bytes)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "seq {seq}");
            }
            "ctrl" => {
                let session = parts.next().ok_or("usage: ctrl <session> <action>")?;
                let action = parts
                    .next()
                    .and_then(parse_action)
                    .ok_or("unknown action")?;
                let seq = self
                    .control
                    .control(session, action)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "seq {seq}");
            }
            "close" => {
                let session = parts.next().ok_or("usage: close <session>")?;
                let reason = parts.collect::<Vec<_>>().join(" ");
                self.control
                    .close(session, if reason.is_empty() { "bye" } else { &reason })
                    .await
                    .map_err(|e| e.to_string())?;
            }
            "help" => {
                let _ = writeln!(out, "commands: discover | offers | sessions | open <peer> [offer] | apdu <session> <hex> | ctrl <session> <action> | close <session> | quit");
            }
            "" => {}
            other => return Err(format!("unknown command: {other}")),
        }
        Ok(out)
    }
}

/// Local control channel. The CLI connects here; it never talks to MQTT.
pub async fn run_control_server(node: Node, socket_path: &str) -> Result<(), std::io::Error> {
    let _ = std::fs::remove_file(socket_path);
    let listener = tokio::net::UnixListener::bind(socket_path)?;
    let cli = Cli::new(node);
    loop {
        let (mut stream, _) = listener.accept().await?;
        let cli = cli.clone();
        tokio::spawn(async move {
            let mut buffer = [0_u8; 4096];
            let Ok(n) = stream.read(&mut buffer).await else {
                return;
            };
            let line = String::from_utf8_lossy(&buffer[..n]).trim().to_string();
            let response = match cli.execute(&line).await {
                Ok(text) => text,
                Err(err) => format!("error: {err}\n"),
            };
            let _ = stream.write_all(response.as_bytes()).await;
        });
    }
}
