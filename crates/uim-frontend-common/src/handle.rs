use tokio::sync::mpsc;

/// Signals flowing from the platform HAL into the MQTT-facing frontend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontendSignal {
    ApduInd(Vec<u8>),
    ConnectInd,
    DisconnectInd,
    PowerUpInd,
    ResetInd,
    RadioState { slot: i32, state: i32 },
    CardInitStatus { app_type: i32, app_state: i32 },
}

/// Cloneable, non-blocking sink used by AIDL/HIDL callback implementations.
/// Binder threads must never block on MQTT, so every callback only enqueues.
#[derive(Clone)]
pub struct FrontendHandle {
    tx: mpsc::UnboundedSender<FrontendSignal>,
}

impl FrontendHandle {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<FrontendSignal>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn emit(&self, signal: FrontendSignal) {
        if self.tx.send(signal).is_err() {
            log::warn!("UIM frontend receiver is gone, dropping signal");
        }
    }

    pub fn apdu_ind(&self, command: &[u8]) {
        self.emit(FrontendSignal::ApduInd(command.to_vec()));
    }

    pub fn connect_ind(&self) {
        self.emit(FrontendSignal::ConnectInd);
    }

    pub fn disconnect_ind(&self) {
        self.emit(FrontendSignal::DisconnectInd);
    }

    pub fn power_up_ind(&self) {
        self.emit(FrontendSignal::PowerUpInd);
    }

    pub fn reset_ind(&self) {
        self.emit(FrontendSignal::ResetInd);
    }

    pub fn radio_state(&self, slot: i32, state: i32) {
        self.emit(FrontendSignal::RadioState { slot, state });
    }

    pub fn card_init_status(&self, app_type: i32, app_state: i32) {
        self.emit(FrontendSignal::CardInitStatus {
            app_type,
            app_state,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn handle_forwards_apdu_without_blocking() {
        let (handle, mut rx) = FrontendHandle::new();
        handle.apdu_ind(&[0x00, 0xA4, 0x00, 0x00]);
        handle.connect_ind();
        assert_eq!(
            rx.recv().await,
            Some(FrontendSignal::ApduInd(vec![0x00, 0xA4, 0x00, 0x00]))
        );
        assert_eq!(rx.recv().await, Some(FrontendSignal::ConnectInd));
    }
}
