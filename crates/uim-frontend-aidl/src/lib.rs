//! QTI AIDL `IUimRemoteServiceClient` frontend.
//!
//! The AIDL files are vendored in `aidl/` and compiled by `rsbinder-aidl`, so
//! the transaction codes and parcel layout match the C++/NDK bridge exactly.
//! This is the generic Qualcomm path; vendor-specific extras (for example
//! ColorOS vSIM marking) are deliberately not implemented here.

use std::sync::Arc;

use bridge_mqtt_node::NodeControl;
use uim_frontend_common::{DeferredFrontend, FrontendConfig, UimBridgeFrontend};

rsbinder::include_aidl!("uimremote");

pub mod client {
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::IUimRemoteServiceClient::*;
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::IUimRemoteServiceClientIndication::*;
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::IUimRemoteServiceClientResponse::*;
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::UimRemoteClientAppInfo::*;
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::UimRemoteClientCardInitStatusType::*;
    pub use crate::vendor::qti::hardware::radio::uim_remote_client::UimRemoteEventReqType::*;
}

mod indication;
mod modem;

pub use indication::{ClientIndication, ClientResponse};
pub use modem::{AidlModem, CLIENT_DESCRIPTOR};

/// Attach an AIDL frontend to an already constructed MQTT node.
pub fn attach(
    deferred: &DeferredFrontend,
    control: NodeControl,
    cfg: FrontendConfig,
) -> Result<Arc<UimBridgeFrontend>, String> {
    let (handle, signals) = uim_frontend_common::FrontendHandle::new();
    let modem = Arc::new(AidlModem::connect(&cfg, handle)?);
    let frontend = UimBridgeFrontend::new(modem, cfg, signals);
    frontend.bind_control(control)?;
    deferred.attach(frontend.clone())?;
    Ok(frontend)
}
