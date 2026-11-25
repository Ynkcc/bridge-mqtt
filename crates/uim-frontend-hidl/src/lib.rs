//! QTI HIDL 1.0 `IUimRemoteServiceClient` frontend.
//!
//! HIDL has no Rust binder stack in this workspace, so the hwbinder side is a
//! small C++ shim (`native/`) exposing a C ABI. Build the real frontend with
//! `--features uim-frontend-hidl/hidl-shim` (or `--features bridge-mqtt/hidl`
//! from the application) and the Android NDK/AOSP environment described in
//! `build.rs`. Without the feature this crate still compiles on the host and
//! [`attach`] returns a descriptive error.

use std::sync::Arc;

use bridge_mqtt_node::NodeControl;
use uim_frontend_common::{DeferredFrontend, FrontendConfig, UimBridgeFrontend};

mod modem;

pub use modem::HidlModem;

/// Attach a HIDL frontend to an already constructed MQTT node.
pub fn attach(
    deferred: &DeferredFrontend,
    control: NodeControl,
    cfg: FrontendConfig,
) -> Result<Arc<UimBridgeFrontend>, String> {
    let (handle, signals) = uim_frontend_common::FrontendHandle::new();
    let modem = Arc::new(HidlModem::connect(&cfg, handle)?);
    let frontend = UimBridgeFrontend::new(modem, cfg, signals);
    frontend.bind_control(control)?;
    deferred.attach(frontend.clone())?;
    Ok(frontend)
}

#[cfg(feature = "hidl-shim")]
mod ffi {
    use std::ffi::c_void;
    use std::os::raw::{c_char, c_int};

    #[repr(C)]
    pub struct UimHidlCallbacks {
        pub on_apdu: Option<unsafe extern "C" fn(*const u8, usize, *mut c_void)>,
        pub on_connect: Option<unsafe extern "C" fn(*mut c_void)>,
        pub on_disconnect: Option<unsafe extern "C" fn(*mut c_void)>,
        pub on_power_up: Option<unsafe extern "C" fn(*mut c_void)>,
        pub on_reset: Option<unsafe extern "C" fn(*mut c_void)>,
        pub cookie: *mut c_void,
    }

    unsafe extern "C" {
        pub fn uim_hidl_open(
            instance: *const c_char,
            slot: i32,
            callbacks: *const UimHidlCallbacks,
        ) -> *mut c_void;
        pub fn uim_hidl_last_error(handle: *mut c_void) -> *const c_char;
        pub fn uim_hidl_send_event(
            handle: *mut c_void,
            event: i32,
            atr: *const u8,
            atr_len: usize,
            has_transport: i32,
            transport: i32,
            has_usage: i32,
            usage: i32,
        ) -> c_int;
        pub fn uim_hidl_send_apdu_response(
            handle: *mut c_void,
            status: i32,
            response: *const u8,
            len: usize,
        ) -> c_int;
        pub fn uim_hidl_close(handle: *mut c_void);
    }
}
