use uim_frontend_common::{FrontendConfig, FrontendHandle, UimEvent, UimModem};

#[cfg(feature = "hidl-shim")]
use std::sync::Arc;

/// HIDL frontend. The shim is only linked with `--features hidl-shim`.
#[cfg(feature = "hidl-shim")]
pub struct HidlModem {
    // Stored as usize so the struct remains Send + Sync without an unsafe impl;
    // the C++ shim guards its mutable state with a mutex.
    handle: usize,
    // Held alive because the C++ shim stores a raw pointer to it as cookie.
    _callbacks: Arc<FrontendHandle>,
}

#[cfg(feature = "hidl-shim")]
impl HidlModem {
    pub fn connect(cfg: &FrontendConfig, handle: FrontendHandle) -> Result<Self, String> {
        use crate::ffi::{self, UimHidlCallbacks};
        use std::ffi::{c_void, CString};

        let instance = CString::new(cfg.instance()).map_err(|err| err.to_string())?;
        let callbacks = Arc::new(handle);
        let table = UimHidlCallbacks {
            on_apdu: Some(on_apdu),
            on_connect: Some(on_connect),
            on_disconnect: Some(on_disconnect),
            on_power_up: Some(on_power_up),
            on_reset: Some(on_reset),
            cookie: Arc::as_ptr(&callbacks) as *mut c_void,
        };

        let raw = unsafe { ffi::uim_hidl_open(instance.as_ptr(), cfg.slot, &table) };
        if raw.is_null() {
            return Err("HIDL service lookup or setCallback failed".to_string());
        }
        log::info!("HIDL UIM frontend registered on {}", cfg.instance());
        Ok(Self {
            handle: raw as usize,
            _callbacks: callbacks,
        })
    }

    fn last_error(&self) -> String {
        use std::ffi::CStr;
        let raw = unsafe { crate::ffi::uim_hidl_last_error(self.handle as *mut _) };
        if raw.is_null() {
            return "unknown HIDL error".to_string();
        }
        unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned()
    }
}

#[cfg(feature = "hidl-shim")]
impl Drop for HidlModem {
    fn drop(&mut self) {
        unsafe { crate::ffi::uim_hidl_close(self.handle as *mut _) }
    }
}

#[cfg(feature = "hidl-shim")]
impl UimModem for HidlModem {
    fn send_event(&self, event: &UimEvent) -> Result<(), String> {
        let atr = event.atr.as_ptr();
        let result = unsafe {
            crate::ffi::uim_hidl_send_event(
                self.handle as *mut _,
                event.code(),
                atr,
                event.atr.len(),
                event.has_transport as i32,
                event.transport,
                event.has_usage as i32,
                event.usage,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(self.last_error())
        }
    }

    fn send_apdu_response(&self, status: i32, response: &[u8]) -> Result<(), String> {
        let result = unsafe {
            crate::ffi::uim_hidl_send_apdu_response(
                self.handle as *mut _,
                status,
                response.as_ptr(),
                response.len(),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(self.last_error())
        }
    }
}

#[cfg(feature = "hidl-shim")]
unsafe extern "C" fn on_apdu(apdu: *const u8, len: usize, cookie: *mut std::ffi::c_void) {
    if cookie.is_null() {
        return;
    }
    let handle = &*(cookie as *const FrontendHandle);
    let command = if apdu.is_null() || len == 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts(apdu, len)
    };
    handle.apdu_ind(command);
}

#[cfg(feature = "hidl-shim")]
fn emit(cookie: *mut std::ffi::c_void, kind: fn(&FrontendHandle)) {
    if cookie.is_null() {
        return;
    }
    let handle = unsafe { &*(cookie as *const FrontendHandle) };
    kind(handle);
}

#[cfg(feature = "hidl-shim")]
unsafe extern "C" fn on_connect(cookie: *mut std::ffi::c_void) {
    emit(cookie, FrontendHandle::connect_ind);
}

#[cfg(feature = "hidl-shim")]
unsafe extern "C" fn on_disconnect(cookie: *mut std::ffi::c_void) {
    emit(cookie, FrontendHandle::disconnect_ind);
}

#[cfg(feature = "hidl-shim")]
unsafe extern "C" fn on_power_up(cookie: *mut std::ffi::c_void) {
    emit(cookie, FrontendHandle::power_up_ind);
}

#[cfg(feature = "hidl-shim")]
unsafe extern "C" fn on_reset(cookie: *mut std::ffi::c_void) {
    emit(cookie, FrontendHandle::reset_ind);
}

/// Host build without the C++ shim. `attach` reports this at runtime.
#[cfg(not(feature = "hidl-shim"))]
pub struct HidlModem;

#[cfg(not(feature = "hidl-shim"))]
impl HidlModem {
    pub fn connect(_cfg: &FrontendConfig, _handle: FrontendHandle) -> Result<Self, String> {
        Err("HIDL frontend needs `--features hidl-shim` and an Android NDK build".to_string())
    }
}

#[cfg(not(feature = "hidl-shim"))]
impl UimModem for HidlModem {
    fn send_event(&self, _event: &UimEvent) -> Result<(), String> {
        Err("HIDL shim is not compiled in".to_string())
    }

    fn send_apdu_response(&self, _status: i32, _response: &[u8]) -> Result<(), String> {
        Err("HIDL shim is not compiled in".to_string())
    }
}
