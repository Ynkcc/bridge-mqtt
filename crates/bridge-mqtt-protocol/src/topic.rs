//! MQTT topic layout for the peer-to-peer bridge.
//!
//! All control traffic lives under `bridge/v1/{region}/`. Inboxes are node
//! specific; announcements and discovery are regional fan-out topics.

pub const VERSION: &str = "bridge/v1";

pub fn announce_topic(region: &str) -> String {
    format!("{VERSION}/{region}/announce")
}

pub fn broadcast_topic(region: &str) -> String {
    format!("{VERSION}/{region}/broadcast")
}

pub fn inbox_topic(region: &str, node_id: &str) -> String {
    format!("{VERSION}/{region}/node/{node_id}/in")
}

pub fn status_topic(region: &str, node_id: &str) -> String {
    format!("{VERSION}/{region}/node/{node_id}/status")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_stable() {
        assert_eq!(announce_topic("lab"), "bridge/v1/lab/announce");
        assert_eq!(broadcast_topic("lab"), "bridge/v1/lab/broadcast");
        assert_eq!(
            inbox_topic("lab", "oneplus"),
            "bridge/v1/lab/node/oneplus/in"
        );
    }
}
