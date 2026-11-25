//! Built-in card backends. No external command-line tools are used.

use std::sync::Mutex;

use async_trait::async_trait;
use bridge_mqtt_protocol::ControlAction;
use futures::executor::block_on;
use rm_client_core::LocalUim;
use rm_qmi::types::uim;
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

type QrtrClient = QmiClient<QrtrTransport<BusSocket>>;

/// `QmiUimCardApplicationState::Ready` and `QmiUimCardApplicationType::USIM`.
const APP_STATE_READY: u8 = 7;
const APP_TYPE_USIM: u8 = 2;

/// Read the AID of the ready USIM application from the modem's card status.
/// The full AID is card specific, so it should not be hardcoded in the config.
fn detect_aid(client: &mut QrtrClient, slot: u8) -> Result<Vec<u8>, String> {
    let status = block_on(client.with_session(async |session| {
        session.call(uim::messages::get_card_status::Request {}).await
    }))
    .map_err(|err| format!("UIM card status: {err}"))?;
    let cards = status
        .card_status
        .ok_or("no card status in UIM response")?
        .cards;
    let card = cards
        .get(usize::from(slot).saturating_sub(1))
        .ok_or_else(|| format!("slot {slot} missing from card status"))?;
    let apps = &card.applications;
    apps.iter()
        .find(|app| {
            app.state == APP_STATE_READY
                && app.type_ == APP_TYPE_USIM
                && !app.application_identifier_value.is_empty()
        })
        .or_else(|| {
            apps.iter().find(|app| {
                app.state == APP_STATE_READY && !app.application_identifier_value.is_empty()
            })
        })
        .map(|app| app.application_identifier_value.clone())
        .ok_or_else(|| format!("no ready application with AID on slot {slot}"))
}

impl RmQmiCardBackend {
    pub fn new(slot: u8, channel: u8, aid: Option<&[u8]>) -> Result<Self, String> {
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

        let aid = match aid {
            Some(aid) if !aid.is_empty() => aid.to_vec(),
            _ => detect_aid(&mut client, slot)?,
        };

        // 0 = allocate a new logical channel; >0 = reuse the given channel.
        // The basic channel (0 on the card) is owned by the modem and QMI
        // rejects APDUs on it (status 1, code 48).
        let channel = if channel == 0 {
            match block_on(client.open_channel(slot, &aid)) {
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
                    block_on(client.open_channel(slot, &aid))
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
        // Use the single auxiliary channel opened at startup. Do not derive the
        // QMI channel from the APDU's low CLA bits (0/A0/80 are all valid CLA
        // values), but do write that channel into the low CLA bits: QMI takes
        // the channel as a separate parameter and does not rewrite the APDU,
        // so CLA and channel_id must agree (same as all historical bridges).
        let qmi_channel = self.info.channel as u8;
        if qmi_channel != 0 {
            command[0] = (command[0] & 0xFC) | (qmi_channel & 0x03);
        }
        let mut client = self.client.lock().map_err(|err| err.to_string())?;
        log::info!(
            "APDU_TRACE QMI_TX slot={} qmi_ch={} aid={} orig={} cmd={}",
            self.info.slot,
            qmi_channel,
            self.info.aid,
            hex::encode(apdu).to_uppercase(),
            hex::encode(&command).to_uppercase()
        );
        let result = block_on(client.transmit(self.info.slot as u8, qmi_channel, &command))
            .map_err(|err| err.to_string());
        match &result {
            Ok(data) => log::info!(
                "APDU_TRACE QMI_RX slot={} qmi_ch={} ok=true resp={}",
                self.info.slot,
                qmi_channel,
                hex::encode(data).to_uppercase()
            ),
            Err(err) => log::info!(
                "APDU_TRACE QMI_RX slot={} qmi_ch={} ok=false err={}",
                self.info.slot,
                qmi_channel,
                err
            ),
        }
        result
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
