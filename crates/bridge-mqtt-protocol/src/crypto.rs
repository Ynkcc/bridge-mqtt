//! Regional trust: every envelope carries an HMAC proof derived from a shared
//! region secret. Any peer can verify it; no broker-side role configuration is
//! needed and MQTT credentials only guard transport access.

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::message::Envelope;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("invalid proof encoding")]
    BadProof,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub fn random_id() -> String {
    let value: u128 = rand::random();
    format!("{value:032x}")
}

fn canonical(envelope: &Envelope) -> Result<Vec<u8>, ProtocolError> {
    let payload = serde_json::to_string(&envelope.payload)?;
    Ok(format!(
        "{}|{}|{}|{}|{}|{}",
        envelope.id, envelope.region, envelope.from, envelope.to, envelope.ts, payload
    )
    .into_bytes())
}

fn mac(secret: &str, envelope: &Envelope) -> Result<[u8; 32], ProtocolError> {
    let mut hmac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    hmac.update(&canonical(envelope)?);
    Ok(hmac.finalize().into_bytes().into())
}

/// Attach the regional proof to an outgoing envelope.
pub fn sign(envelope: &mut Envelope, secret: &str) -> Result<(), ProtocolError> {
    envelope.proof = hex::encode(mac(secret, envelope)?);
    Ok(())
}

/// Verify that an envelope was produced by a peer holding the region secret.
pub fn verify(envelope: &Envelope, secret: &str) -> bool {
    let Ok(received) = hex::decode(&envelope.proof) else {
        return false;
    };
    let Ok(message) = canonical(envelope) else {
        return false;
    };
    let mut hmac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    hmac.update(&message);
    hmac.verify_slice(&received).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Capability, Payload};

    #[test]
    fn proof_verifies_only_with_the_right_secret() {
        let mut envelope = Envelope::new(
            "lab",
            "a",
            "b",
            Payload::Discover {
                request_id: "r1".into(),
                needs: vec![Capability::CardProvider],
            },
        );
        sign(&mut envelope, "shared").unwrap();
        assert!(verify(&envelope, "shared"));
        assert!(!verify(&envelope, "wrong"));

        envelope.payload = Payload::Heartbeat {
            session_id: "s".into(),
        };
        assert!(!verify(&envelope, "shared"));
    }
}
