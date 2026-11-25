use std::sync::Arc;

use async_trait::async_trait;
use bridge_mqtt_node::{CardInfo, UimFrontend};
use bridge_mqtt_protocol::{Capability, ControlAction};
use tokio::sync::OnceCell;

use crate::frontend::UimBridgeFrontend;

/// Placeholder frontend that lets `Node` be constructed before the HAL is
/// attached: the HAL needs a `FrontendHandle`, and the frontend needs the
/// `NodeControl` returned by `Node::new`.
#[derive(Clone)]
pub struct DeferredFrontend {
    // Shared across clones: Node keeps one clone before attach() runs.
    inner: Arc<OnceCell<Arc<UimBridgeFrontend>>>,
    capabilities: Vec<Capability>,
}

impl DeferredFrontend {
    pub fn new(capabilities: Vec<Capability>) -> Self {
        Self {
            inner: Arc::new(OnceCell::new()),
            capabilities,
        }
    }

    pub fn attach(&self, frontend: Arc<UimBridgeFrontend>) -> Result<(), String> {
        self.inner
            .set(frontend)
            .map_err(|_| "frontend already attached".to_string())
    }
}

#[async_trait]
impl UimFrontend for DeferredFrontend {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }

    async fn on_peer(&self, node_id: &str, info: &CardInfo) {
        if let Some(inner) = self.inner.get() {
            inner.on_peer(node_id, info).await;
        }
    }

    async fn on_session_ready(&self, session_id: &str, info: &CardInfo) {
        if let Some(inner) = self.inner.get() {
            inner.on_session_ready(session_id, info).await;
        }
    }

    async fn on_apdu_response(&self, session_id: &str, seq: u64, response: &[u8]) {
        if let Some(inner) = self.inner.get() {
            inner.on_apdu_response(session_id, seq, response).await;
        }
    }

    async fn on_event(&self, session_id: &str, action: ControlAction) {
        if let Some(inner) = self.inner.get() {
            inner.on_event(session_id, action).await;
        }
    }

    async fn on_session_closed(&self, session_id: &str, reason: &str) {
        if let Some(inner) = self.inner.get() {
            inner.on_session_closed(session_id, reason).await;
        }
    }
}
