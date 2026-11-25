use crate::config::DEFAULT_ATR;

pub const EVENT_CONN_UNAVAILABLE: i32 = 0;
pub const EVENT_CONN_AVAILABLE: i32 = 1;
pub const EVENT_CARD_INSERTED: i32 = 2;
pub const EVENT_CARD_REMOVED: i32 = 3;
pub const EVENT_CARD_ERROR: i32 = 4;
pub const EVENT_CARD_RESET: i32 = 5;
pub const EVENT_CARD_WAKEUP: i32 = 6;

/// Transport value used by both HAL flavours: IP (2).
pub const TRANSPORT_IP: i32 = 2;
/// Usage value used by both HAL flavours: NORMAL (1).
pub const USAGE_NORMAL: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    ConnUnavailable,
    ConnAvailable,
    CardInserted,
    CardRemoved,
    CardError,
    CardReset,
    CardWakeup,
}

impl EventKind {
    pub fn code(self) -> i32 {
        match self {
            Self::ConnUnavailable => EVENT_CONN_UNAVAILABLE,
            Self::ConnAvailable => EVENT_CONN_AVAILABLE,
            Self::CardInserted => EVENT_CARD_INSERTED,
            Self::CardRemoved => EVENT_CARD_REMOVED,
            Self::CardError => EVENT_CARD_ERROR,
            Self::CardReset => EVENT_CARD_RESET,
            Self::CardWakeup => EVENT_CARD_WAKEUP,
        }
    }

    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            EVENT_CONN_UNAVAILABLE => Some(Self::ConnUnavailable),
            EVENT_CONN_AVAILABLE => Some(Self::ConnAvailable),
            EVENT_CARD_INSERTED => Some(Self::CardInserted),
            EVENT_CARD_REMOVED => Some(Self::CardRemoved),
            EVENT_CARD_ERROR => Some(Self::CardError),
            EVENT_CARD_RESET => Some(Self::CardReset),
            EVENT_CARD_WAKEUP => Some(Self::CardWakeup),
            _ => None,
        }
    }
}

/// HAL-neutral UIM Remote event. Both AIDL and HIDL frontends map this to
/// their own parcelable/struct; the numeric fields already use the shared
/// Qualcomm enum values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UimEvent {
    pub kind: EventKind,
    pub atr: Vec<u8>,
    pub has_transport: bool,
    pub transport: i32,
    pub has_usage: bool,
    pub usage: i32,
}

impl UimEvent {
    pub fn simple(kind: EventKind) -> Self {
        Self {
            kind,
            atr: Vec::new(),
            has_transport: false,
            transport: 0,
            has_usage: false,
            usage: 0,
        }
    }

    pub fn conn_available(atr: Vec<u8>) -> Self {
        Self {
            kind: EventKind::ConnAvailable,
            atr,
            has_transport: true,
            transport: TRANSPORT_IP,
            has_usage: true,
            usage: USAGE_NORMAL,
        }
    }

    pub fn reset(atr: Vec<u8>) -> Self {
        Self {
            kind: EventKind::CardReset,
            atr,
            has_transport: true,
            transport: TRANSPORT_IP,
            has_usage: true,
            usage: USAGE_NORMAL,
        }
    }

    pub fn default_reset() -> Self {
        Self::reset(DEFAULT_ATR.to_vec())
    }

    pub fn code(&self) -> i32 {
        self.kind.code()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_codes_match_qualcomm_enums() {
        assert_eq!(EventKind::ConnUnavailable.code(), 0);
        assert_eq!(EventKind::ConnAvailable.code(), 1);
        assert_eq!(EventKind::CardInserted.code(), 2);
        assert_eq!(EventKind::CardReset.code(), 5);
        assert_eq!(EventKind::from_code(5), Some(EventKind::CardReset));
        assert_eq!(EventKind::from_code(99), None);
    }

    #[test]
    fn reset_event_carries_atr_and_transport() {
        let event = UimEvent::reset(vec![0x3B, 0x00]);
        assert_eq!(event.code(), 5);
        assert_eq!(event.atr, vec![0x3B, 0x00]);
        assert!(event.has_transport);
        assert_eq!(event.transport, TRANSPORT_IP);
        assert!(event.has_usage);
        assert_eq!(event.usage, USAGE_NORMAL);
    }
}
