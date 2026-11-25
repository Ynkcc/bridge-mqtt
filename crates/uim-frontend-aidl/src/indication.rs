use rsbinder::{BinderResult, Interface, Strong};
use uim_frontend_common::FrontendHandle;

use crate::client::{
    IUimRemoteServiceClient, IUimRemoteServiceClientIndication, IUimRemoteServiceClientResponse,
    UimRemoteClientCardInitStatusType,
};

pub struct ClientResponse;

impl Interface for ClientResponse {}

#[allow(non_snake_case)]
impl IUimRemoteServiceClientResponse for ClientResponse {
    fn uimRemoteServiceClientApduResp(&self, slot: i32, status: i32) -> BinderResult<()> {
        log::debug!("[resp] apdu slot={slot} status={status}");
        Ok(())
    }

    fn uimRemoteServiceClientEventResp(&self, slot: i32, status: i32) -> BinderResult<()> {
        log::debug!("[resp] event slot={slot} status={status}");
        Ok(())
    }
}

pub struct ClientIndication {
    _service: Strong<dyn IUimRemoteServiceClient>,
    handle: FrontendHandle,
}

impl ClientIndication {
    pub fn new(service: Strong<dyn IUimRemoteServiceClient>, handle: FrontendHandle) -> Self {
        Self {
            _service: service,
            handle,
        }
    }
}

impl Interface for ClientIndication {}

#[allow(non_snake_case)]
impl IUimRemoteServiceClientIndication for ClientIndication {
    fn uimRemoteServiceClientApduInd(&self, command: &[u8]) -> BinderResult<()> {
        self.handle.apdu_ind(command);
        Ok(())
    }

    fn uimRemoteServiceClientCardInitStatusInd(
        &self,
        status: &UimRemoteClientCardInitStatusType,
    ) -> BinderResult<()> {
        for app in &status.appInfo {
            self.handle.card_init_status(app.appType, app.appState);
        }
        Ok(())
    }

    fn uimRemoteServiceClientConnectInd(&self) -> BinderResult<()> {
        self.handle.connect_ind();
        Ok(())
    }

    fn uimRemoteServiceClientDisconnectInd(&self) -> BinderResult<()> {
        self.handle.disconnect_ind();
        Ok(())
    }

    fn uimRemoteServiceClientPowerDownInd(&self, _power_down: bool, _mode: i32) -> BinderResult<()> {
        Ok(())
    }

    fn uimRemoteServiceClientPowerUpInd(
        &self,
        _power_up: bool,
        _slot: i32,
        _has_voltage_class: bool,
        _voltage_class: i32,
    ) -> BinderResult<()> {
        self.handle.power_up_ind();
        Ok(())
    }

    fn uimRemoteServiceClientResetInd(&self) -> BinderResult<()> {
        self.handle.reset_ind();
        Ok(())
    }

    fn uimRemoteServiceClientServiceInd(&self, _available: bool) -> BinderResult<()> {
        Ok(())
    }

    fn uimRemoteServiceClientRadioStateIndication(
        &self,
        slot: i32,
        state: i32,
    ) -> BinderResult<()> {
        self.handle.radio_state(slot, state);
        Ok(())
    }
}
