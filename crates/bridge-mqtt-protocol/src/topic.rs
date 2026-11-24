//! MQTT topic paths for the v2 protocol.
//!
//! ```text
//! {prefix}/v2/presence/{node_id}               retained liveness/capabilities
//! {prefix}/v2/discover                         broadcast discovery requests
//! {prefix}/v2/node/{node_id}/inbox             directed non-session messages
//! {prefix}/v2/node/{node_id}/session/{id}/in   directed session messages
//! ```

use crate::message::{Envelope, Payload, BROADCAST};

pub const DEFAULT_PREFIX: &str = "bridge";

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TopicError {
    #[error("invalid topic value: {0}")]
    Invalid(String),
    #[error("unknown topic: {0:?}")]
    Unknown(String),
    #[error("message does not match topic: {0}")]
    Mismatch(String),
}

fn valid(value: &str) -> bool {
    !value.is_empty()
        && !value
            .chars()
            .any(|c| matches!(c, '/' | '+' | '#') || c.is_control() || c.is_whitespace())
}

fn check(kind: &str, value: &str) -> Result<(), TopicError> {
    if valid(value) {
        Ok(())
    } else {
        Err(TopicError::Invalid(format!("{kind} {value:?}")))
    }
}

pub fn validate_node_id(node_id: &str) -> Result<(), TopicError> {
    check("node_id", node_id)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopicRef<'a> {
    Presence { node_id: &'a str },
    Discover,
    Inbox { node_id: &'a str },
    Session { node_id: &'a str, session_id: &'a str },
}

impl TopicRef<'_> {
    pub fn validate(&self, envelope: &Envelope, self_node_id: &str) -> Result<(), TopicError> {
        let mismatch = |why: &str| TopicError::Mismatch(why.into());
        match self {
            Self::Presence { node_id } => {
                if envelope.to == BROADCAST
                    && envelope.from == *node_id
                    && matches!(envelope.payload, Payload::Announce { .. })
                {
                    Ok(())
                } else {
                    Err(mismatch("presence"))
                }
            }
            Self::Discover => {
                if envelope.to == BROADCAST && matches!(envelope.payload, Payload::Discover { .. }) {
                    Ok(())
                } else {
                    Err(mismatch("discover"))
                }
            }
            Self::Inbox { node_id } => {
                if *node_id == self_node_id && envelope.to == self_node_id {
                    Ok(())
                } else {
                    Err(mismatch("inbox"))
                }
            }
            Self::Session {
                node_id,
                session_id,
            } => {
                if *node_id == self_node_id
                    && envelope.to == self_node_id
                    && envelope.session_id() == Some(*session_id)
                {
                    Ok(())
                } else {
                    Err(mismatch("session"))
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topics {
    base: String,
}

impl Topics {
    pub fn new(prefix: &str) -> Result<Self, TopicError> {
        if prefix.split('/').any(|segment| !valid(segment)) {
            return Err(TopicError::Invalid(format!("prefix {prefix:?}")));
        }
        Ok(Self {
            base: format!("{prefix}/v2"),
        })
    }

    pub fn announce_topic(&self, node_id: &str) -> Result<String, TopicError> {
        check("node_id", node_id)?;
        Ok(format!("{}/presence/{node_id}", self.base))
    }

    pub fn discover_topic(&self) -> String {
        format!("{}/discover", self.base)
    }

    pub fn inbox_topic(&self, node_id: &str) -> Result<String, TopicError> {
        check("node_id", node_id)?;
        Ok(format!("{}/node/{node_id}/inbox", self.base))
    }

    pub fn session_topic(&self, node_id: &str, session_id: &str) -> Result<String, TopicError> {
        check("node_id", node_id)?;
        check("session_id", session_id)?;
        Ok(format!(
            "{}/node/{node_id}/session/{session_id}/in",
            self.base
        ))
    }

    pub fn direct_topic(&self, node_id: &str, session_id: Option<&str>) -> Result<String, TopicError> {
        match session_id {
            Some(session_id) => self.session_topic(node_id, session_id),
            None => self.inbox_topic(node_id),
        }
    }

    pub fn subscriptions(&self, node_id: &str) -> Result<Vec<String>, TopicError> {
        check("node_id", node_id)?;
        Ok(vec![
            format!("{}/presence/+", self.base),
            self.discover_topic(),
            self.inbox_topic(node_id)?,
            format!("{}/node/{node_id}/session/+/in", self.base),
        ])
    }

    pub fn parse<'a>(&self, topic: &'a str) -> Result<TopicRef<'a>, TopicError> {
        let rest = topic
            .strip_prefix(&self.base)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(|| TopicError::Unknown(topic.into()))?;
        let unknown = || TopicError::Unknown(topic.into());
        let segments: Vec<&str> = rest.split('/').collect();
        match segments.as_slice() {
            ["presence", node_id] => {
                check("node_id", node_id).map_err(|_| unknown())?;
                Ok(TopicRef::Presence { node_id })
            }
            ["discover"] => Ok(TopicRef::Discover),
            ["node", node_id, "inbox"] => {
                check("node_id", node_id).map_err(|_| unknown())?;
                Ok(TopicRef::Inbox { node_id })
            }
            ["node", node_id, "session", session_id, "in"] => {
                check("node_id", node_id).map_err(|_| unknown())?;
                check("session_id", session_id).map_err(|_| unknown())?;
                Ok(TopicRef::Session {
                    node_id,
                    session_id,
                })
            }
            _ => Err(unknown()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Capability;

    #[test]
    fn paths_are_stable_and_parse_back() {
        let topics = Topics::new(DEFAULT_PREFIX).unwrap();
        let paths = [
            topics.announce_topic("node-a").unwrap(),
            topics.discover_topic(),
            topics.inbox_topic("node-b").unwrap(),
            topics.session_topic("node-b", "s-1").unwrap(),
        ];
        assert_eq!(paths[0], "bridge/v2/presence/node-a");
        assert_eq!(paths[1], "bridge/v2/discover");
        assert_eq!(paths[2], "bridge/v2/node/node-b/inbox");
        assert_eq!(paths[3], "bridge/v2/node/node-b/session/s-1/in");
        assert_eq!(topics.parse(&paths[0]).unwrap(), TopicRef::Presence { node_id: "node-a" });
        assert_eq!(topics.parse(&paths[1]).unwrap(), TopicRef::Discover);
        assert_eq!(topics.parse(&paths[2]).unwrap(), TopicRef::Inbox { node_id: "node-b" });
        assert_eq!(
            topics.parse(&paths[3]).unwrap(),
            TopicRef::Session { node_id: "node-b", session_id: "s-1" }
        );
    }

    #[test]
    fn invalid_segments_are_rejected() {
        assert!(Topics::new("bridge/+").is_err());
        assert!(Topics::new("").is_err());
        assert!(validate_node_id("a/b").is_err());
        assert!(check("session_id", "").is_err());
    }

    #[test]
    fn envelope_must_match_topic() {
        let topics = Topics::new(DEFAULT_PREFIX).unwrap();
        let announce = Envelope::new(
            "node-a",
            BROADCAST,
            Payload::Announce {
                capabilities: vec![Capability::CardProvider],
                cards: Vec::new(),
            },
        );
        let apdu = Envelope::new(
            "node-a",
            "node-b",
            Payload::ApduReq {
                session_id: "s-1".into(),
                seq: 1,
                apdu: "00A4".into(),
            },
        );
        assert!(topics.parse("bridge/v2/unknown").is_err());
        assert!(topics
            .parse("bridge/v2/presence/node-a")
            .unwrap()
            .validate(&announce, "node-b")
            .is_ok());
        assert!(topics
            .parse("bridge/v2/node/node-b/session/s-2/in")
            .unwrap()
            .validate(&apdu, "node-b")
            .is_err());
    }
}
