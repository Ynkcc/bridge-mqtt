use std::time::Duration;

use bridge_mqtt_protocol::Capability;

/// Physical-card ATR reported when no ATR is supplied by the card backend.
pub const DEFAULT_ATR: &[u8] = &[
    0x3B, 0x9F, 0x94, 0x80, 0x1F, 0xC7, 0x80, 0x31, 0xE0, 0x73, 0xFE, 0x21, 0x1B, 0x63, 0x62, 0x13,
    0x4E, 0x83, 0x00, 0x90, 0x00, 0xFA,
];

#[derive(Clone, Debug)]
pub struct FrontendConfig {
    /// UIM Remote slot used for EventReq / ApduReq.
    pub slot: i32,
    /// HAL instance, e.g. `uimRemoteClient0`. `None` derives it from `slot`.
    pub instance: Option<String>,
    /// ATR sent with CARD_RESET. Empty means "use the ATR from CardInfo".
    pub atr: Vec<u8>,
    /// Optional card_id filter used by auto-bind.
    pub card_id: Option<String>,
    /// Optional AID filter used by auto-bind.
    pub aid: Option<String>,
    pub auto_bind: bool,
    pub capabilities: Vec<Capability>,
    pub apdu_timeout: Duration,
    pub bind_interval: Duration,
    pub bind_retry: Duration,
    pub bind_timeout: Duration,
    pub watchdog: Duration,
    /// Cache read-only APDU replies to avoid repeated MQTT round trips during
    /// SIM initialisation. Disabled by default for safety.
    pub apdu_cache: bool,
}

impl Default for FrontendConfig {
    fn default() -> Self {
        Self {
            slot: 0,
            instance: None,
            atr: DEFAULT_ATR.to_vec(),
            card_id: None,
            aid: None,
            auto_bind: true,
            capabilities: vec![Capability::UimConsumer, Capability::Controller],
            apdu_timeout: Duration::from_secs(30),
            bind_interval: Duration::from_secs(5),
            bind_retry: Duration::from_secs(1),
            bind_timeout: Duration::from_secs(15),
            watchdog: Duration::from_secs(10),
            apdu_cache: false,
        }
    }
}

impl FrontendConfig {
    pub fn instance(&self) -> String {
        self.instance
            .clone()
            .unwrap_or_else(|| format!("uimRemoteClient{}", self.slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_is_derived_from_slot() {
        let mut config = FrontendConfig::default();
        assert_eq!(config.instance(), "uimRemoteClient0");
        config.slot = 1;
        assert_eq!(config.instance(), "uimRemoteClient1");
        config.instance = Some("custom".into());
        assert_eq!(config.instance(), "custom");
    }
}
