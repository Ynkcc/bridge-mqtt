//! Built-in card backends. No external command-line tools are used.

use std::sync::Mutex;

use async_trait::async_trait;
use bridge_mqtt_protocol::ControlAction;
use futures::executor::block_on;
use rm_client_core::LocalUim;
use rm_qmi::{BusSocket, QmiClient, QrtrTransport};

use crate::backend::{CardBackend, CardInfo};

/// In-memory card used for loopback tests and protocol bring-up.
pub struct MockCardBackend {
    info: CardInfo,
    response: Vec<u8>,
}

impl MockCardBackend {
    pub fn new(slot: i32, channel: i32) -> Self {
        Self {
            info: CardInfo {
                slot,
                channel,
                aid: "A0000000871002FF86FFFF89FFFFFFFF".into(),
                atr: Some("3B9F94801FC78031E073FE211B6362134E83009000FA".into()),
            },
            response: vec![0x90, 0x00],
        }
    }
}

#[async_trait]
impl CardBackend for MockCardBackend {
    async fn info(&self) -> CardInfo {
        self.info.clone()
    }

    async fn transmit(&self, _apdu: &[u8]) -> Result<Vec<u8>, String> {
        Ok(self.response.clone())
    }

    async fn control(&self, _action: ControlAction) -> Result<(), String> {
        Ok(())
    }
}

/// Physical card through the pure-Rust QRTR/QMI client (`rm-qmi`).
pub struct RmQmiCardBackend {
    client: Mutex<QmiClient<QrtrTransport<BusSocket>>>,
    info: CardInfo,
}

impl RmQmiCardBackend {
    pub fn new(slot: u8, channel: u8, aid: &[u8]) -> Result<Self, String> {
        let transport =
            QrtrTransport::open_socket().map_err(|err| format!("open QRTR socket: {err}"))?;
        let mut client = QmiClient::new(transport);

        let slot = if slot == 0 {
            let state = block_on(client.state()).map_err(|err| format!("UIM state: {err}"))?;
            state
                .iter()
                .find(|(_, info)| info.present && info.ready)
                .map(|(slot, _)| *slot)
                .ok_or("no ready USIM found")?
        } else {
            slot
        };

        // 0 = allocate a new logical channel; >0 = reuse the given channel.
        // The basic channel (0 on the card) is owned by the modem and QMI
        // rejects APDUs on it (status 1, code 48).
        let channel = if channel == 0 {
            match block_on(client.open_channel(slot, aid)) {
                Ok(channel) => channel,
                Err(err) => {
                    // A previous provider process may have left its logical
                    // channel open in the modem. Reclaim the small ID space
                    // (1..=4) before giving up, so a daemon restart does not
                    // require rebooting the phone.
                    log::warn!("open logical channel failed ({err}), reclaiming stale channels");
                    for stale in 1..=4u8 {
                        let _ = block_on(client.close_channel(slot, stale));
                    }
                    block_on(client.open_channel(slot, aid))
                        .map_err(|err| format!("open logical channel: {err}"))?
                }
            }
        } else {
            channel
        };

        let atr = block_on(client.state())
            .ok()
            .and_then(|state| state.get(&slot).and_then(|info| info.atr.clone()))
            .map(|bytes| bytes.iter().map(|byte| format!("{byte:02X}")).collect());

        Ok(Self {
            client: Mutex::new(client),
            info: CardInfo {
                slot: slot as i32,
                channel: channel as i32,
                aid: aid.iter().map(|byte| format!("{byte:02X}")).collect(),
                atr,
            },
        })
    }
}

#[async_trait]
impl CardBackend for RmQmiCardBackend {
    async fn info(&self) -> CardInfo {
        self.info.clone()
    }

    async fn transmit(&self, apdu: &[u8]) -> Result<Vec<u8>, String> {
        if apdu.is_empty() {
            return Err("empty APDU".into());
        }
        let mut command = apdu.to_vec();
        // Only derive logical-channel bits when using an auxiliary channel.
        if self.info.channel != 0 {
            command[0] = (command[0] & 0xFC) | (self.info.channel as u8 & 0x03);
        }
        let mut client = self.client.lock().map_err(|err| err.to_string())?;
        block_on(client.transmit(self.info.slot as u8, self.info.channel as u8, &command))
            .map_err(|err| err.to_string())
    }

    async fn control(&self, action: ControlAction) -> Result<(), String> {
        if action != ControlAction::Reset {
            return Ok(());
        }
        let mut client = self.client.lock().map_err(|err| err.to_string())?;
        block_on(client.reset(self.info.slot as u8))
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}
