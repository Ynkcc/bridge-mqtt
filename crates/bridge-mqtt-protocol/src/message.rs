//! Wire messages. Every message is an authenticated envelope; roles are never
//! encoded in the node itself, only capabilities and the current session.

use serde::{Deserialize, Serialize};

pub type NodeId = String;
pub type SessionId = String;
pub const BROADCAST: &str = "*";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// This node can access a physical USIM (slot is chosen at runtime).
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Payload {
    /// Retained liveness/capability announcement.
    Announce {
        capabilities: Vec<Capability>,
        /// Hex ATR when this node currently has a usable card.
        atr: Option<String>,
        aid: Option<String>,
        channel: Option<i32>,
    },
    /// Ask the region for a card with the given properties.
    Discover {
        request_id: String,
        needs: Vec<Capability>,
    },
    /// A provider offers a concrete card for a discovery request.
    Offer {
        request_id: String,
        offer_id: String,
        slot: i32,
        aid: String,
        atr: Option<String>,
    },
    /// Consumer binds an offer into a session.
    SessionOpen {
        request_id: String,
        offer_id: String,
        session_id: SessionId,
    },
    SessionAccept {
        session_id: SessionId,
        channel: i32,
        atr: Option<String>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Unique message id, used by the receiver for de-duplication.
    pub id: String,
    pub region: String,
    pub from: NodeId,
    pub to: NodeId,
    /// Unix timestamp in milliseconds.
    pub ts: u64,
    pub payload: Payload,
    /// Hex HMAC-SHA256 over the canonical fields; proves regional membership.
    pub proof: String,
}

impl Envelope {
    pub fn new(
        region: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        payload: Payload,
    ) -> Self {
        Self {
            id: crate::crypto::random_id(),
            region: region.into(),
            from: from.into(),
            to: to.into(),
            ts: crate::crypto::now_ms(),
            payload,
            proof: String::new(),
        }
    }

    pub fn is_for(&self, node_id: &str) -> bool {
        self.to == BROADCAST || self.to == node_id
    }

    pub fn session_id(&self) -> Option<&str> {
        match &self.payload {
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
        let mut envelope = Envelope::new(
            "lab",
            "a",
            BROADCAST,
            Payload::Discover {
                request_id: "r1".into(),
                needs: vec![Capability::CardProvider],
            },
        );
        envelope.proof = "00".into();
        let json = to_json(&envelope).unwrap();
        assert_eq!(from_json(&json).unwrap(), envelope);
    }

    #[test]
    fn session_id_is_extracted() {
        let envelope = Envelope::new(
            "lab",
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
