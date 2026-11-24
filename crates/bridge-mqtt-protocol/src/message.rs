//! Wire messages. Roles are never encoded in the node itself, only
//! capabilities and the current card-bound session.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub fn random_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

pub type NodeId = String;
pub type SessionId = String;
pub type CardId = String;
pub const BROADCAST: &str = "*";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// This node can access one or more physical USIMs.
    CardProvider,
    /// This node needs a card and can drive an AIDL/HIDL UIM frontend.
    UimConsumer,
    /// This node may issue control commands (reset/power/connect/...).
    Controller,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    Reset,
    PowerOn,
    PowerOff,
    Connect,
    Disconnect,
    TransferAtr,
    Status,
}

/// Description of one card offered by a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardSpec {
    /// Stable per-node card identifier, used to bind sessions.
    pub card_id: CardId,
    pub slot: i32,
    pub aid: String,
    pub atr: Option<String>,
    pub channel: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Payload {
    /// Retained liveness/capability announcement, including every local card.
    Announce {
        capabilities: Vec<Capability>,
        #[serde(default)]
        cards: Vec<CardSpec>,
    },
    /// Ask the deployment for a card; filters are optional.
    Discover {
        request_id: String,
        needs: Vec<Capability>,
        card_id: Option<CardId>,
        aid: Option<String>,
    },
    /// A provider offers one concrete card for a discovery request.
    Offer {
        request_id: String,
        offer_id: String,
        card_id: CardId,
        spec: CardSpec,
    },
    /// Consumer binds one offered card into a session.
    SessionOpen {
        request_id: String,
        offer_id: String,
        card_id: CardId,
        session_id: SessionId,
    },
    SessionAccept {
        session_id: SessionId,
        card_id: CardId,
        spec: CardSpec,
    },
    SessionReject {
        session_id: SessionId,
        reason: String,
    },
    ApduReq {
        session_id: SessionId,
        seq: u64,
        /// Upper-case hex APDU.
        apdu: String,
    },
    ApduResp {
        session_id: SessionId,
        seq: u64,
        /// Upper-case hex response, empty on error.
        response: String,
        error: Option<String>,
    },
    ControlReq {
        session_id: SessionId,
        seq: u64,
        action: ControlAction,
    },
    ControlResp {
        session_id: SessionId,
        seq: u64,
        action: ControlAction,
        error: Option<String>,
    },
    Heartbeat {
        session_id: SessionId,
    },
    SessionClose {
        session_id: SessionId,
        reason: String,
    },
}

impl Payload {
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Payload::SessionOpen { session_id, .. }
            | Payload::SessionAccept { session_id, .. }
            | Payload::SessionReject { session_id, .. }
            | Payload::ApduReq { session_id, .. }
            | Payload::ApduResp { session_id, .. }
            | Payload::ControlReq { session_id, .. }
            | Payload::ControlResp { session_id, .. }
            | Payload::Heartbeat { session_id }
            | Payload::SessionClose { session_id, .. } => Some(session_id),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Unique message id, used by the receiver for de-duplication.
    pub id: String,
    pub from: NodeId,
    pub to: NodeId,
    /// Unix timestamp in milliseconds.
    pub ts: u64,
    pub payload: Payload,
}

impl Envelope {
    pub fn new(from: impl Into<String>, to: impl Into<String>, payload: Payload) -> Self {
        Self {
            id: random_id(),
            from: from.into(),
            to: to.into(),
            ts: now_ms(),
            payload,
        }
    }

    pub fn is_for(&self, node_id: &str) -> bool {
        self.to == BROADCAST || self.to == node_id
    }

    pub fn session_id(&self) -> Option<&str> {
        self.payload.session_id()
    }
}

pub fn to_json(envelope: &Envelope) -> Result<String, serde_json::Error> {
    serde_json::to_string(envelope)
}

pub fn from_json(text: &str) -> Result<Envelope, serde_json::Error> {
    serde_json::from_str(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip() {
        let envelope = Envelope::new(
            "a",
            BROADCAST,
            Payload::Discover {
                request_id: "r1".into(),
                needs: vec![Capability::CardProvider],
                card_id: None,
                aid: None,
            },
        );
        let json = to_json(&envelope).unwrap();
        assert_eq!(from_json(&json).unwrap(), envelope);
    }

    #[test]
    fn session_id_is_extracted() {
        let envelope = Envelope::new(
            "a",
            "b",
            Payload::ApduReq {
                session_id: "s1".into(),
                seq: 7,
                apdu: "00A40000".into(),
            },
        );
        assert_eq!(envelope.session_id(), Some("s1"));
    }
}
