//! MQTT topics. The whole deployment is one trust domain, so there is no
//! region segment: every node subscribes to the same fixed set of topics.

pub const VERSION: &str = "bridge/v1";

pub fn announce_topic() -> &'static str {
    "bridge/v1/announce"
}

pub fn broadcast_topic() -> &'static str {
    "bridge/v1/broadcast"
}

pub fn inbox_topic(node_id: &str) -> String {
    format!("{VERSION}/node/{node_id}/in")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_stable() {
        assert_eq!(announce_topic(), "bridge/v1/announce");
        assert_eq!(broadcast_topic(), "bridge/v1/broadcast");
        assert_eq!(inbox_topic("oneplus"), "bridge/v1/node/oneplus/in");
    }
}
