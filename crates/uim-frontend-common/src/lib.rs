//! HAL-neutral UIM Remote frontend shared by the AIDL and HIDL implementations.
//!
//! It owns card discovery/session binding, serialises APDU indications, and
//! correlates MQTT `seq` values with APDU responses. Platform crates only need
//! to implement [`UimModem`] and forward HAL callbacks via [`FrontendHandle`].

pub mod config;
pub mod deferred;
pub mod event;
pub mod frontend;
pub mod handle;
pub mod modem;

pub use config::{FrontendConfig, DEFAULT_ATR};
pub use deferred::DeferredFrontend;
pub use event::{EventKind, UimEvent, EVENT_CARD_INSERTED, EVENT_CARD_RESET, EVENT_CONN_AVAILABLE, EVENT_CONN_UNAVAILABLE};
pub use frontend::UimBridgeFrontend;
pub use handle::{FrontendHandle, FrontendSignal};
pub use modem::{RecordingModem, UimModem};
