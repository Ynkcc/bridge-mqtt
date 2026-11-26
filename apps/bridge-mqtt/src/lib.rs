//! Shared config, command dispatch and local control channel.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bridge_mqtt_node::{
    CardBackend, Config, MockCardBackend, Node, NodeControl, OfferInfo, ProxyConfig,
    RmQmiCardBackend, SessionState,
};
use bridge_mqtt_protocol::{
    validate_node_id, Capability, CardId, ControlAction, TopicError, Topics, DEFAULT_PREFIX,
};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Deserialize)]
pub struct AppConfig {
    pub node_id: String,
    #[serde(default = "default_topic_prefix")]
    pub topic_prefix: String,
    pub broker: BrokerConfig,
    pub frontend: FrontendConfig,
    #[serde(default)]
    pub cards: Vec<CardConfig>,
    pub control_socket: Option<String>,
}

fn default_topic_prefix() -> String {
    DEFAULT_PREFIX.to_string()
}

#[derive(Deserialize)]
pub struct BrokerConfig {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    pub keep_alive_secs: Option<u64>,
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub apdu_qos0: Option<bool>,
}

#[derive(Deserialize, Clone)]
pub struct FrontendConfig {
    /// `log` keeps the old behaviour; `aidl` / `hidl` attach a UIM frontend.
    #[serde(default = "default_frontend_kind")]
    pub kind: String,
    pub capabilities: Vec<Capability>,
    pub auto_bind: Option<bool>,
    #[serde(default)]
    pub instance: Option<String>,
    #[serde(default = "default_uim_slot")]
    pub slot: i32,
    #[serde(default)]
    pub atr: Option<String>,
    #[serde(default)]
    pub card_id: Option<String>,
    #[serde(default)]
    pub aid: Option<String>,
    #[serde(default)]
    pub apdu_timeout_ms: Option<u64>,
    #[serde(default)]
    pub bind_interval_ms: Option<u64>,
    #[serde(default)]
    pub bind_retry_ms: Option<u64>,
    #[serde(default)]
    pub watchdog_ms: Option<u64>,
    #[serde(default)]
    pub apdu_cache: Option<bool>,
}

fn default_frontend_kind() -> String {
    "log".to_string()
}

fn default_uim_slot() -> i32 {
    0
}

impl FrontendConfig {
    pub fn to_uim_config(
        &self,
    ) -> Result<uim_frontend_common::FrontendConfig, String> {
        use uim_frontend_common::FrontendConfig as UimFrontendConfig;

        // Leave ATR empty when not explicitly configured: on_session_ready
        // then uses the real ATR from the provider's CardInfo. Falling back to
        // DEFAULT_ATR here would override it and make the modem initialise a
        // different card than the one actually bridged.
        let atr = match self.atr.as_deref() {
            Some(value) if !value.is_empty() => hex::decode(value)
                .map_err(|err| format!("bad frontend ATR: {err}"))?,
            _ => Vec::new(),
        };
        let mut config = UimFrontendConfig {
            slot: self.slot,
            instance: self.instance.clone(),
            atr,
            card_id: self.card_id.clone().filter(|value| !value.is_empty()),
            aid: self.aid.clone().filter(|value| !value.is_empty()),
            auto_bind: self.auto_bind.unwrap_or(true),
            capabilities: self.capabilities.clone(),
            ..UimFrontendConfig::default()
        };
        if let Some(ms) = self.apdu_timeout_ms {
            config.apdu_timeout = Duration::from_millis(ms);
        }
        if let Some(ms) = self.bind_interval_ms {
            config.bind_interval = Duration::from_millis(ms);
        }
        if let Some(ms) = self.bind_retry_ms {
            config.bind_retry = Duration::from_millis(ms);
        }
        if let Some(ms) = self.watchdog_ms {
            config.watchdog = Duration::from_millis(ms);
        }
        config.apdu_cache = self.apdu_cache.unwrap_or(false);
        Ok(config)
    }
}

#[derive(Deserialize, Clone)]
pub struct CardConfig {
    pub id: String,
    pub kind: String,
    #[serde(default = "default_slot")]
    pub slot: u8,
    #[serde(default = "default_channel")]
    pub channel: u8,
    #[serde(default)]
    pub aid: Option<String>,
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

pub fn runtime_config(
    config: &AppConfig,
    node_id: Option<String>,
) -> Result<Config, TopicError> {
    let node_id = node_id.unwrap_or_else(|| config.node_id.clone());
    validate_node_id(&node_id)?;
    let topics = Topics::new(&config.topic_prefix)?;
    Ok(Config {
        node_id,
        topics,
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
        proxy: config.broker.proxy.clone(),
        apdu_qos0: config.broker.apdu_qos0.unwrap_or(false),
    })
}

pub fn control_socket(config: &AppConfig) -> String {
    config
        .control_socket
        .clone()
        .unwrap_or_else(|| format!("/tmp/bridge-mqtt-{}.sock", config.node_id))
}

fn build_backend(config: &CardConfig) -> Result<Arc<dyn CardBackend>, String> {
    match config.kind.as_str() {
        "mock" => Ok(Arc::new(MockCardBackend::new(
            config.slot as i32,
            config.channel as i32,
        ))),
        "qmi" => {
            let aid = config
                .aid
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(hex::decode)
                .transpose()
                .map_err(|err| format!("bad AID: {err}"))?;
            Ok(Arc::new(RmQmiCardBackend::new(
                config.slot,
                config.channel,
                aid.as_deref(),
            )?))
        }
        other => Err(format!("unknown card backend: {other}")),
    }
}

pub fn build_cards(
    configs: &[CardConfig],
) -> Result<BTreeMap<CardId, Arc<dyn CardBackend>>, String> {
    let mut cards = BTreeMap::new();
    for config in configs {
        if config.id.is_empty() {
            return Err("card id must not be empty".into());
        }
        if cards.contains_key(&config.id) {
            return Err(format!("duplicate card id: {}", config.id));
        }
        cards.insert(config.id.clone(), build_backend(config)?);
    }
    Ok(cards)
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

    async fn wait_sessions_empty(&self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.control.sessions().await.is_empty() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("sessions did not close in time".into());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn wait_offer(
        &self,
        request_id: &str,
        card_id: &str,
        timeout: Duration,
    ) -> Result<OfferInfo, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(offer) = self
                .control
                .offers()
                .await
                .into_iter()
                .find(|offer| offer.request_id == request_id && offer.card_id == card_id)
            {
                return Ok(offer);
            }
            if Instant::now() >= deadline {
                return Err(format!("no offer for {card_id} from this discovery"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn wait_session_active(&self, session: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            let state = self
                .control
                .sessions()
                .await
                .into_iter()
                .find(|(id, _)| id == session)
                .map(|(_, info)| info.state);
            if state == Some(SessionState::Active) {
                return Ok(());
            }
            if state.is_none() || Instant::now() >= deadline {
                return Err(format!("session {session} was not accepted"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Execute one command and return its output as text.
    pub async fn execute(&self, line: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut parts = line.split_whitespace();
        let command = parts.next().unwrap_or("");
        match command {
            "discover" => {
                let card_id = parts.next().filter(|v| *v != "-");
                let aid = parts.next().filter(|v| *v != "-");
                let id = self
                    .control
                    .discover(card_id, aid)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "request {id}");
            }
            "cards" => {
                for spec in self.control.local_cards().await {
                    let _ = writeln!(
                        out,
                        "{} slot={} channel={} aid={} atr={:?}",
                        spec.card_id, spec.slot, spec.channel, spec.aid, spec.atr
                    );
                }
            }
            "offers" => {
                for offer in self.node.offers().await {
                    let _ = writeln!(
                        out,
                        "{} {} {} peer={} slot={} channel={} aid={} atr={:?}",
                        offer.offer_id,
                        offer.card_id,
                        offer.spec.card_id,
                        offer.peer,
                        offer.spec.slot,
                        offer.spec.channel,
                        offer.spec.aid,
                        offer.spec.atr
                    );
                }
            }
            "sessions" => {
                for (id, info) in self.node.sessions().await {
                    let _ = writeln!(
                        out,
                        "{id} peer={} card={} state={:?}",
                        info.peer,
                        info.card_id.as_deref().unwrap_or("-"),
                        info.state
                    );
                }
            }
            "open" => {
                let offer_id = parts.next().ok_or("usage: open <offer_id>")?;
                let session = self
                    .control
                    .open_session(offer_id)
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
            "select" => {
                // One CLI operation for two-standby: wait until the old card is
                // really removed, then bind only an offer from this discovery
                // and require SessionAccept before reporting success.
                let card_id = parts.next().ok_or("usage: select <card_id>")?;
                let sessions: Vec<String> = self
                    .control
                    .sessions()
                    .await
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                for session in sessions {
                    self.control
                        .close(&session, "select")
                        .await
                        .map_err(|e| e.to_string())?;
                }
                self.wait_sessions_empty(Duration::from_secs(8)).await?;
                let request_id = self
                    .control
                    .discover(Some(card_id), None)
                    .await
                    .map_err(|e| e.to_string())?;
                let offer = self
                    .wait_offer(&request_id, card_id, Duration::from_secs(12))
                    .await?;
                let session = self
                    .control
                    .open_session(&offer.offer_id)
                    .await
                    .map_err(|e| e.to_string())?;
                if let Err(err) = self
                    .wait_session_active(&session, Duration::from_secs(12))
                    .await
                {
                    let _ = self.control.close(&session, "select failed").await;
                    return Err(err);
                }
                let _ = writeln!(out, "selected {card_id} session {session}");
            }
            "local" => {
                let sessions: Vec<String> = self
                    .control
                    .sessions()
                    .await
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                for session in sessions {
                    self.control
                        .close(&session, "local")
                        .await
                        .map_err(|e| e.to_string())?;
                }
                self.wait_sessions_empty(Duration::from_secs(8)).await?;
                let _ = writeln!(out, "local card selected");
            }
            "help" => {
                let _ = writeln!(out, "commands: cards | discover [card_id|-) [aid|-] | offers | sessions | open <offer_id> | apdu <session> <hex> | ctrl <session> <action> | close <session> | select <card_id> | local | quit");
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
