//! Pluggable card access and UIM frontend interfaces.
//!
//! A node is neither a server nor a client: it declares capabilities and the
//! protocol decides at runtime which side of a session it plays.

use bridge_mqtt_protocol::{Capability, ControlAction};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardInfo {
    pub slot: i32,
    pub aid: String,
    pub atr: Option<String>,
    pub channel: i32,
}

#[async_trait::async_trait]
pub trait CardBackend: Send + Sync {
    /// Stable description announced to peers.
    async fn info(&self) -> CardInfo;

    /// Send one APDU to the physical card.
    async fn transmit(&self, apdu: &[u8]) -> Result<Vec<u8>, String>;

    /// Apply a UIM control action, when the backend supports it.
    async fn control(&self, _action: ControlAction) -> Result<(), String> {
        Ok(())
    }
}

#[async_trait::async_trait]
pub trait UimFrontend: Send + Sync {
    fn capabilities(&self) -> Vec<Capability>;

    async fn on_peer(&self, _node_id: &str, _info: &CardInfo) {}

    async fn on_session_ready(&self, _session_id: &str, _info: &CardInfo) {}

    async fn on_apdu_response(&self, _session_id: &str, _seq: u64, _response: &[u8]) {}

    /// The card backend could not execute an APDU. Frontends should fail the
    /// outstanding request immediately instead of waiting for their own timeout.
    async fn on_apdu_error(&self, _session_id: &str, _seq: u64, _error: &str) {}

    async fn on_event(&self, _session_id: &str, _action: ControlAction) {}

    async fn on_session_closed(&self, _session_id: &str, _reason: &str) {}
}

/// Frontend used by pure card providers and diagnostics.
pub struct LoggingFrontend {
    capabilities: Option<Vec<Capability>>,
}

impl LoggingFrontend {
    pub fn new() -> Self {
        Self { capabilities: None }
    }

    pub fn with_capabilities(capabilities: Vec<Capability>) -> Self {
        Self {
            capabilities: Some(capabilities),
        }
    }
}

impl Default for LoggingFrontend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl UimFrontend for LoggingFrontend {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities
            .clone()
            .unwrap_or_else(|| vec![Capability::CardProvider, Capability::Controller])
    }

    async fn on_peer(&self, node_id: &str, info: &CardInfo) {
        log::info!("peer {node_id}: {info:?}");
    }

    async fn on_session_ready(&self, session_id: &str, info: &CardInfo) {
        log::info!("session {session_id} ready: {info:?}");
    }

    async fn on_apdu_response(&self, session_id: &str, seq: u64, response: &[u8]) {
        let hex: String = response.iter().map(|byte| format!("{byte:02X}")).collect();
        log::info!("apdu response {session_id}/{seq}: {hex}");
    }

    async fn on_session_closed(&self, session_id: &str, reason: &str) {
        log::info!("session {session_id} closed: {reason}");
    }
}
