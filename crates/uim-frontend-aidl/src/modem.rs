use std::thread;
use std::time::Duration;

use rsbinder::{Client, Strong, Uri};
use uim_frontend_common::{FrontendConfig, FrontendHandle, UimEvent, UimModem};

use crate::client::{
    BnUimRemoteServiceClientIndication, BnUimRemoteServiceClientResponse, IUimRemoteServiceClient,
    UimRemoteEventReqType,
};
use crate::indication::{ClientIndication, ClientResponse};

pub const CLIENT_DESCRIPTOR: &str =
    "vendor.qti.hardware.radio.uim_remote_client.IUimRemoteServiceClient";

fn wait_for_service(
    client: &Client,
    name: &str,
) -> Result<Strong<dyn IUimRemoteServiceClient>, String> {
    for attempt in 0..10 {
        match client.try_get::<dyn IUimRemoteServiceClient>(name) {
            Ok(Some(service)) => return Ok(service),
            Ok(None) => {}
            Err(err) => return Err(format!("lookup {name} failed: {err}")),
        }
        if attempt < 9 {
            thread::sleep(Duration::from_secs(1));
        }
    }
    Err(format!("service {name} not found"))
}

/// Talks directly to the vendor `IUimRemoteServiceClient` HAL via kernel binder.
pub struct AidlModem {
    service: Strong<dyn IUimRemoteServiceClient>,
    slot: i32,
}

impl AidlModem {
    pub fn connect(cfg: &FrontendConfig, handle: FrontendHandle) -> Result<Self, String> {
        let name = format!("{CLIENT_DESCRIPTOR}/{}", cfg.instance());
        let client = Client::open(Uri::kernel()).map_err(|err| format!("binder init failed: {err}"))?;
        let service = wait_for_service(&client, &name)?;

        let response = BnUimRemoteServiceClientResponse::new_binder(ClientResponse);
        let indication = BnUimRemoteServiceClientIndication::new_binder(ClientIndication::new(
            service.clone(),
            handle,
        ));
        service
            .setCallback(&response, &indication)
            .map_err(|err| format!("setCallback failed: {err}"))?;

        log::info!("AIDL UIM frontend registered on {name}");
        Ok(Self {
            service,
            slot: cfg.slot,
        })
    }
}

fn to_aidl_request(event: &UimEvent) -> UimRemoteEventReqType {
    UimRemoteEventReqType {
        event: event.code(),
        atr: event.atr.clone(),
        has_transport: event.has_transport,
        transport: event.transport,
        has_usage: event.has_usage,
        usage: event.usage,
        ..Default::default()
    }
}

impl UimModem for AidlModem {
    fn send_event(&self, event: &UimEvent) -> Result<(), String> {
        let request = to_aidl_request(event);
        self.service
            .uimRemoteServiceClientEventReq(self.slot, &request)
            .map_err(|err| format!("eventReq({}) failed: {err}", event.code()))
    }

    fn send_apdu_response(&self, status: i32, response: &[u8]) -> Result<(), String> {
        self.service
            .uimRemoteServiceClientApduReq(self.slot, status, response)
            .map_err(|err| format!("apduReq failed: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use uim_frontend_common::EventKind;

    use super::*;

    #[test]
    fn event_maps_to_generated_parcelable() {
        let request = to_aidl_request(&UimEvent::reset(vec![0x3B, 0x00]));
        assert_eq!(request.event, 5);
        assert_eq!(request.atr, vec![0x3B, 0x00]);
        assert!(request.has_transport);
        assert_eq!(request.transport, 2);
        assert!(request.has_usage);
        assert_eq!(request.usage, 1);

        let simple = to_aidl_request(&UimEvent::simple(EventKind::CardInserted));
        assert_eq!(simple.event, 2);
        assert!(!simple.has_transport);
        assert!(simple.atr.is_empty());
    }
}
