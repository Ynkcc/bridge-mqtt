//! Built-in card backends.

use std::process::Command;

use async_trait::async_trait;
use bridge_mqtt_protocol::ControlAction;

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

/// Physical card via `qmicli`. Runs synchronously on a blocking thread.
pub struct QmiCardBackend {
    qmicli: String,
    lib_path: String,
    slot: i32,
    channel: i32,
    aid: String,
}

impl QmiCardBackend {
    pub fn new(
        qmicli: impl Into<String>,
        lib_path: impl Into<String>,
        slot: i32,
        channel: i32,
        aid: impl Into<String>,
    ) -> Self {
        Self {
            qmicli: qmicli.into(),
            lib_path: lib_path.into(),
            slot,
            channel,
            aid: aid.into(),
        }
    }
}

fn run_qmicli(qmicli: &str, lib_path: &str, args: &[String]) -> Result<String, String> {
    let output = Command::new(qmicli)
        .env("LD_LIBRARY_PATH", lib_path)
        .args(args)
        .output()
        .map_err(|err| format!("run {qmicli}: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(format!("qmicli produced no output: {}", stderr.trim()));
    }
    Ok(stdout)
}

fn completed_value(text: &str) -> Option<&str> {
    let pos = text.find("completed:")?;
    Some(text[pos + "completed:".len()..].trim())
}

#[async_trait]
impl CardBackend for QmiCardBackend {
    async fn info(&self) -> CardInfo {
        CardInfo {
            slot: self.slot,
            channel: self.channel,
            aid: self.aid.clone(),
            atr: None,
        }
    }

    async fn transmit(&self, apdu: &[u8]) -> Result<Vec<u8>, String> {
        if apdu.is_empty() {
            return Err("empty APDU".into());
        }
        let mut command = apdu.to_vec();
        command[0] = (command[0] & 0xFC) | (self.channel as u8 & 0x03);
        let apdu_hex: String = command.iter().map(|byte| format!("{byte:02X}")).collect();
        let args = vec![
            "-d".to_string(),
            "qrtr://0".to_string(),
            format!(
                "--uim-send-apdu={},{},{}",
                self.slot, self.channel, apdu_hex
            ),
        ];
        let qmicli = self.qmicli.clone();
        let lib_path = self.lib_path.clone();
        let out = tokio::task::spawn_blocking(move || run_qmicli(&qmicli, &lib_path, &args))
            .await
            .map_err(|err| err.to_string())??;
        let value = completed_value(&out).ok_or_else(|| format!("APDU failed: {out}"))?;

        let bytes = value.as_bytes();
        let mut response = Vec::new();
        let mut i = 0;
        while i + 1 < bytes.len() {
            while i < bytes.len() && matches!(bytes[i], b' ' | b':' | b'\t' | b'\n' | b'\r') {
                i += 1;
            }
            if i + 1 >= bytes.len() {
                break;
            }
            let hi = (bytes[i] as char).to_digit(16);
            let lo = (bytes[i + 1] as char).to_digit(16);
            match (hi, lo) {
                (Some(hi), Some(lo)) => response.push((hi as u8) << 4 | lo as u8),
                _ => break,
            }
            i += 2;
        }
        Ok(response)
    }
}
