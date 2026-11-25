use crate::event::UimEvent;

/// Platform-facing side of a UIM Remote frontend. Implemented by the AIDL and
/// HIDL crates; both only need to send events and APDU responses back to the
/// vendor HAL.
pub trait UimModem: Send + Sync + 'static {
    fn send_event(&self, event: &UimEvent) -> Result<(), String>;
    fn send_apdu_response(&self, status: i32, response: &[u8]) -> Result<(), String>;
}

/// Records commands instead of touching a real HAL; useful in tests and for
/// bringing up the MQTT side on a host machine.
#[derive(Default)]
pub struct RecordingModem {
    events: std::sync::Mutex<Vec<UimEvent>>,
    responses: std::sync::Mutex<Vec<(i32, Vec<u8>)>>,
}

impl RecordingModem {
    pub fn events(&self) -> Vec<UimEvent> {
        self.events.lock().unwrap().clone()
    }

    pub fn responses(&self) -> Vec<(i32, Vec<u8>)> {
        self.responses.lock().unwrap().clone()
    }
}

impl UimModem for RecordingModem {
    fn send_event(&self, event: &UimEvent) -> Result<(), String> {
        self.events.lock().unwrap().push(event.clone());
        Ok(())
    }

    fn send_apdu_response(&self, status: i32, response: &[u8]) -> Result<(), String> {
        self.responses
            .lock()
            .unwrap()
            .push((status, response.to_vec()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_modem_keeps_events_and_responses() {
        let modem = RecordingModem::default();
        modem.send_event(&UimEvent::default_reset()).unwrap();
        modem.send_apdu_response(0, &[0x90, 0x00]).unwrap();
        assert_eq!(modem.events()[0].code(), 5);
        assert_eq!(modem.responses(), vec![(0, vec![0x90, 0x00])]);
    }
}
