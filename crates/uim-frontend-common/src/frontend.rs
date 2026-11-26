use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bridge_mqtt_node::{CardInfo, NodeControl, SessionState, UimFrontend};
use bridge_mqtt_protocol::{Capability, ControlAction};
use tokio::sync::{mpsc, oneshot, Mutex, Notify, OnceCell};

use crate::config::FrontendConfig;
use crate::event::{EventKind, UimEvent};
use crate::handle::FrontendSignal;
use crate::modem::UimModem;

/// Commands flowing from the MQTT-facing frontend to the platform HAL.
#[derive(Clone, Debug)]
enum ModemCommand {
    Event(UimEvent),
    ApduResponse { status: i32, response: Vec<u8> },
}

struct ApduJob {
    command: Vec<u8>,
}

struct Shared {
    session: Mutex<Option<String>>,
    atr: StdMutex<Vec<u8>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Vec<u8>, String>>>>,
    early: Mutex<HashMap<u64, Vec<u8>>>,
    last_activity: StdMutex<Instant>,
    waiting_radio: AtomicBool,
    binding: AtomicBool,
    binding_since: Mutex<Instant>,
    changed: Notify,
    apdu_cache: Mutex<HashMap<Vec<u8>, Vec<u8>>>,
    apdu_pending_keys: Mutex<HashMap<u64, (Vec<u8>, Option<Vec<u8>>)>>,
    last_61_command: StdMutex<Vec<u8>>,
}

/// UimFrontend that bridges MQTT card sessions to a UIM Remote HAL.
///
/// APDU indications are queued and processed one at a time because the modem
/// expects a response per indication and the MQTT transport is asynchronous.
pub struct UimBridgeFrontend {
    control: OnceCell<NodeControl>,
    cfg: FrontendConfig,
    shared: Arc<Shared>,
    modem_tx: mpsc::UnboundedSender<ModemCommand>,
    apdu_tx: mpsc::UnboundedSender<ApduJob>,
}

impl UimBridgeFrontend {
    /// Build the frontend and start its worker tasks. `signals` comes from
    /// [`FrontendHandle::new`](crate::FrontendHandle::new).
    pub fn new<M: UimModem>(
        modem: Arc<M>,
        cfg: FrontendConfig,
        signals: mpsc::UnboundedReceiver<FrontendSignal>,
    ) -> Arc<Self> {
        let (modem_tx, modem_rx) = mpsc::unbounded_channel();
        let (apdu_tx, apdu_rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            session: Mutex::new(None),
            atr: StdMutex::new(cfg.atr.clone()),
            pending: Mutex::new(HashMap::new()),
            early: Mutex::new(HashMap::new()),
            last_activity: StdMutex::new(Instant::now()),
            waiting_radio: AtomicBool::new(false),
            binding: AtomicBool::new(false),
            binding_since: Mutex::new(Instant::now()),
            changed: Notify::new(),
            apdu_cache: Mutex::new(HashMap::new()),
            apdu_pending_keys: Mutex::new(HashMap::new()),
            last_61_command: StdMutex::new(Vec::new()),
        });
        let frontend = Arc::new(Self {
            control: OnceCell::new(),
            cfg,
            shared,
            modem_tx,
            apdu_tx,
        });

        tokio::spawn(modem_worker(modem, modem_rx));

        let worker = frontend.clone();
        tokio::spawn(async move { worker.signal_loop(signals).await });

        let worker = frontend.clone();
        tokio::spawn(async move { worker.apdu_loop(apdu_rx).await });

        let worker = frontend.clone();
        tokio::spawn(async move { worker.bind_loop().await });

        let worker = frontend.clone();
        tokio::spawn(async move { worker.watchdog_loop().await });

        frontend
    }

    /// Supply the node control handle after `Node::new` has been called.
    pub fn bind_control(&self, control: NodeControl) -> Result<(), String> {
        self.control
            .set(control)
            .map_err(|_| "node control already bound".to_string())
    }

    fn send_event(&self, event: UimEvent) {
        if self.modem_tx.send(ModemCommand::Event(event)).is_err() {
            log::warn!("modem worker stopped, dropping event");
        }
    }

    fn send_apdu_response(&self, status: i32, response: Vec<u8>) {
        if self
            .modem_tx
            .send(ModemCommand::ApduResponse { status, response })
            .is_err()
        {
            log::warn!("modem worker stopped, dropping APDU response");
        }
    }

    fn send_card_reset(&self) {
        let atr = self.shared.atr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.send_event(UimEvent::reset(atr));
    }

    fn note_activity(&self) {
        *self.shared.last_activity.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    fn cacheable_apdu(command: &[u8]) -> bool {
        if command.len() < 2 {
            return false;
        }
        (command[0] == 0x00 || command[0] == 0x80)
            && matches!(command[1], 0xA4 | 0xB0 | 0xB2 | 0xC0 | 0xF2)
    }

    fn invalidates_cache(command: &[u8]) -> bool {
        command.len() >= 2 && matches!(command[1], 0xD4 | 0xDA | 0xDC | 0xD6 | 0xE2)
    }

    async fn cache_key(&self, command: &[u8]) -> Option<Vec<u8>> {
        if !self.cfg.apdu_cache || !Self::cacheable_apdu(command) {
            return None;
        }
        if command[1] == 0xC0 {
            let last = self
                .shared
                .last_61_command
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if last.is_empty() {
                return None;
            }
            let mut key = vec![0xC0];
            key.extend_from_slice(&last);
            key.extend_from_slice(command);
            Some(key)
        } else {
            Some(command.to_vec())
        }
    }

    async fn clear_cache(&self) {
        self.shared.apdu_cache.lock().await.clear();
        self.shared.apdu_pending_keys.lock().await.clear();
        *self
            .shared
            .last_61_command
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Vec::new();
    }

    async fn store_cached_response(&self, seq: u64, result: &Result<Vec<u8>, String>) {
        let Some((command, key)) = self.shared.apdu_pending_keys.lock().await.remove(&seq) else {
            return;
        };
        let Ok(response) = result else {
            return;
        };
        if response.len() >= 2 {
            let sw = u16::from_be_bytes([response[response.len() - 2], response[response.len() - 1]]);
            if sw == 0x9000 || (response[0] == 0x61 && response.len() == 2) {
                if let Some(key) = key {
                    self.shared.apdu_cache.lock().await.insert(key, response.clone());
                }
            }
        }
        if response.first() == Some(&0x61) {
            *self
                .shared
                .last_61_command
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = command;
        }
    }

    async fn signal_loop(&self, mut signals: mpsc::UnboundedReceiver<FrontendSignal>) {
        while let Some(signal) = signals.recv().await {
            match signal {
                FrontendSignal::ApduInd(command) => {
                    self.note_activity();
                    if self.apdu_tx.send(ApduJob { command }).is_err() {
                        log::warn!("APDU worker stopped, dropping indication");
                    }
                }
                FrontendSignal::ConnectInd | FrontendSignal::PowerUpInd | FrontendSignal::ResetInd => {
                    log::debug!("UIM connect/power/reset indication, re-pushing CARD_RESET");
                    self.note_activity();
                    self.send_card_reset();
                }
                FrontendSignal::DisconnectInd => {
                    log::debug!("UIM disconnect indication");
                }
                FrontendSignal::RadioState { state, .. } => {
                    if state == 0 {
                        self.shared.waiting_radio.store(true, Ordering::SeqCst);
                    } else if self.shared.waiting_radio.swap(false, Ordering::SeqCst) {
                        let atr = self.shared.atr.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        self.send_event(UimEvent::conn_available(atr));
                    }
                }
                FrontendSignal::CardInitStatus {
                    app_type,
                    app_state,
                } => {
                    log::debug!("cardInitStatus app_type={app_type} app_state={app_state}");
                }
            }
        }
    }

    async fn wait_session(&self) -> Option<String> {
        let started = Instant::now();
        loop {
            if let Some(session) = self.shared.session.lock().await.clone() {
                return Some(session);
            }
            if started.elapsed() >= self.cfg.apdu_timeout {
                return None;
            }
            tokio::select! {
                _ = self.shared.changed.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }
    }

    async fn apdu_loop(&self, mut jobs: mpsc::UnboundedReceiver<ApduJob>) {
        while let Some(job) = jobs.recv().await {
            self.handle_apdu(job).await;
        }
    }

    async fn handle_apdu(&self, job: ApduJob) {
        let Some(control) = self.control.get() else {
            log::warn!("APDU received before node control was bound");
            self.send_apdu_response(1, Vec::new());
            return;
        };
        let Some(session) = self.wait_session().await else {
            log::warn!("APDU dropped: no card session available");
            self.send_apdu_response(1, Vec::new());
            return;
        };

        let key = match self.cache_key(&job.command).await {
            Some(key) => Some(key),
            None => {
                if Self::invalidates_cache(&job.command) {
                    self.clear_cache().await;
                }
                None
            }
        };
        if let Some(cached_key) = &key {
            let cached = self.shared.apdu_cache.lock().await.get(cached_key).cloned();
            if let Some(response) = cached {
                log::info!(
                    "APDU_TRACE CACHE_HIT session={} apdu={} resp={}",
                    session,
                    hex::encode(&job.command).to_uppercase(),
                    hex::encode(&response).to_uppercase()
                );
                if response.len() == 2 && response[0] == 0x61 {
                    *self
                        .shared
                        .last_61_command
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = job.command.clone();
                }
                self.send_apdu_response(0, response);
                return;
            }
        }

        let sent = Instant::now();
        let seq = match control.apdu(&session, &job.command).await {
            Ok(seq) => seq,
            Err(err) => {
                log::warn!("APDU publish failed: {err}");
                self.send_apdu_response(1, Vec::new());
                return;
            }
        };
        self.shared
            .apdu_pending_keys
            .lock()
            .await
            .insert(seq, (job.command.clone(), key));
        log::info!(
            "APDU_TRACE HAL_IND instance={:?} slot={} session={} seq={} apdu={}",
            self.cfg.instance,
            self.cfg.slot,
            session,
            seq,
            hex::encode(&job.command).to_uppercase()
        );

        // Register the waiter before checking for an early reply: the response
        // can arrive while the publish call is still returning. Lock pending
        // before early, matching on_apdu_response / on_apdu_error's order.
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.shared.pending.lock().await;
            if let Some(response) = self.shared.early.lock().await.remove(&seq) {
                log::info!(
                    "APDU_TRACE HAL_RESP session={} seq={} status=0 early=true resp={}",
                    session,
                    seq,
                    hex::encode(&response).to_uppercase()
                );
                log::info!(
                    "APDU_TRACE LATENCY session={} seq={} ms={} early=true",
                    session,
                    seq,
                    sent.elapsed().as_millis()
                );
                self.store_cached_response(seq, &Ok(response.clone())).await;
                self.send_apdu_response(0, response);
                return;
            }
            pending.insert(seq, tx);
        }
        let outcome = tokio::time::timeout(self.cfg.apdu_timeout, rx).await;
        self.shared.pending.lock().await.remove(&seq);
        log::info!(
            "APDU_TRACE LATENCY session={} seq={} ms={} early=false",
            session,
            seq,
            sent.elapsed().as_millis()
        );

        match outcome {
            Ok(Ok(Ok(response))) => {
                log::info!(
                    "APDU_TRACE HAL_RESP session={} seq={} status=0 resp={}",
                    session,
                    seq,
                    hex::encode(&response).to_uppercase()
                );
                self.send_apdu_response(0, response)
            }
            Ok(Ok(Err(err))) => {
                log::warn!("APDU {seq} failed on provider: {err}");
                log::info!("APDU_TRACE HAL_RESP session={} seq={} status=1 err={}", session, seq, err);
                self.send_apdu_response(1, Vec::new());
            }
            Ok(Err(_)) => {
                log::warn!("APDU {seq} response channel closed");
                log::info!("APDU_TRACE HAL_RESP session={} seq={} status=1 err=channel-closed", session, seq);
                self.send_apdu_response(1, Vec::new());
            }
            Err(_) => {
                log::warn!("APDU {seq} timed out after {:?}", self.cfg.apdu_timeout);
                log::info!("APDU_TRACE HAL_RESP session={} seq={} status=1 err=timeout", session, seq);
                self.send_apdu_response(1, Vec::new());
            }
        }
    }

    async fn bind_loop(&self) {
        if !self.cfg.auto_bind {
            return;
        }
        loop {
            let Some(control) = self.control.get() else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            };
            // An Offered session without SessionAccept is not usable; treating
            // it as bound would leave auto-bind stuck after a provider restart.
            let has_session = self.shared.session.lock().await.is_some()
                || control
                    .sessions()
                    .await
                    .iter()
                    .any(|(_, session)| session.state == SessionState::Active);
            if has_session {
                tokio::time::sleep(self.cfg.bind_interval).await;
                continue;
            }

            if self.shared.binding.load(Ordering::SeqCst) {
                let since = *self.shared.binding_since.lock().await;
                if since.elapsed() < self.cfg.bind_timeout {
                    tokio::time::sleep(self.cfg.bind_retry).await;
                    continue;
                }
                log::warn!("session open timed out, retrying card discovery");
                self.shared.binding.store(false, Ordering::SeqCst);
            }

            self.shared.binding.store(true, Ordering::SeqCst);
            *self.shared.binding_since.lock().await = Instant::now();

            let request_id = match control
                .discover(self.cfg.card_id.as_deref(), self.cfg.aid.as_deref())
                .await
            {
                Ok(id) => id,
                Err(err) => {
                    log::warn!("discover failed: {err}");
                    self.shared.binding.store(false, Ordering::SeqCst);
                    tokio::time::sleep(self.cfg.bind_interval).await;
                    continue;
                }
            };

            tokio::time::sleep(self.cfg.bind_retry).await;
            let offer = control
                .offers()
                .await
                .into_iter()
                .find(|offer| offer.request_id == request_id);
            match offer {
                Some(offer) => {
                    log::info!("opening card {} from {}", offer.card_id, offer.peer);
                    if let Err(err) = control.open_session(&offer.offer_id).await {
                        log::warn!("open_session failed: {err}");
                        self.shared.binding.store(false, Ordering::SeqCst);
                    }
                }
                None => self.shared.binding.store(false, Ordering::SeqCst),
            }
            tokio::time::sleep(self.cfg.bind_interval).await;
        }
    }

    async fn watchdog_loop(&self) {
        // A quiet modem is the healthy steady state after the virtual card has
        // been initialized. Sending CONN_UNAVAILABLE on idle used to make the
        // modem remove the card and tear down its PDN. Recovery of a missing
        // session belongs to bind_loop, not to this idle timer.
        loop {
            tokio::time::sleep(self.cfg.watchdog).await;
            let idle = self
                .shared
                .last_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .elapsed();
            let session = self.shared.session.lock().await.clone();
            match session {
                Some(session) => log::trace!("UIM idle for {idle:?}, keeping session {session}"),
                None => log::debug!("no active UIM session for {idle:?}, waiting for auto-bind"),
            }
        }
    }

    /// Complete an APDU by seq, whether the provider replied with data or an error.
    async fn resolve_apdu(&self, seq: u64, result: Result<Vec<u8>, String>) {
        self.store_cached_response(seq, &result).await;
        if let Some(tx) = self.shared.pending.lock().await.remove(&seq) {
            let _ = tx.send(result);
            return;
        }
        let mut early = self.shared.early.lock().await;
        if early.len() >= 256 {
            early.clear();
        }
        match result {
            Ok(response) => {
                early.insert(seq, response);
            }
            Err(_) => {
                early.remove(&seq);
            }
        }
    }
}

#[async_trait]
impl UimFrontend for UimBridgeFrontend {
    fn capabilities(&self) -> Vec<Capability> {
        self.cfg.capabilities.clone()
    }

    async fn on_peer(&self, node_id: &str, _info: &CardInfo) {
        log::debug!("UIM peer announced: {node_id}");
    }

    async fn on_session_ready(&self, session_id: &str, info: &CardInfo) {
        let atr = if self.cfg.atr.is_empty() {
            info.atr
                .as_deref()
                .and_then(|hex| hex::decode(hex).ok())
                .filter(|bytes| !bytes.is_empty())
                .unwrap_or_else(|| self.cfg.atr.clone())
        } else {
            self.cfg.atr.clone()
        };
        *self.shared.atr.lock().unwrap_or_else(|e| e.into_inner()) = atr.clone();
        self.shared.binding.store(false, Ordering::SeqCst);
        *self.shared.session.lock().await = Some(session_id.to_string());
        self.clear_cache().await;
        self.note_activity();
        self.shared.changed.notify_waiters();

        log::info!("UIM session {session_id} ready, pushing virtual card");
        self.send_event(UimEvent::conn_available(atr.clone()));
        self.send_event(UimEvent::simple(EventKind::CardInserted));
        self.send_event(UimEvent::reset(atr));
    }

    async fn on_apdu_response(&self, _session_id: &str, seq: u64, response: &[u8]) {
        self.note_activity();
        self.resolve_apdu(seq, Ok(response.to_vec())).await;
    }

    async fn on_apdu_error(&self, session_id: &str, seq: u64, error: &str) {
        log::warn!("APDU {seq} failed on the provider: {error}");
        self.resolve_apdu(seq, Err(error.to_string())).await;
        if error.contains("unknown session") {
            // The provider restarted and no longer owns this session. Drop the
            // local binding so bind_loop can discover a new offer; otherwise
            // auto-bind would keep treating the dead session as usable.
            let mut current = self.shared.session.lock().await;
            if current.as_deref() == Some(session_id) {
                current.take();
                drop(current);
                if let Some(control) = self.control.get() {
                    let _ = control.close(session_id, "provider lost session").await;
                }
                self.shared.changed.notify_waiters();
            }
        }
    }

    async fn on_event(&self, session_id: &str, action: ControlAction) {
        if action == ControlAction::Reset {
            self.send_card_reset();
            return;
        }
        let Some(control) = self.control.get() else {
            return;
        };
        let label = format!("{action:?}");
        if let Err(err) = control.control(session_id, action).await {
            log::warn!("control {label} failed: {err}");
        }
    }

    async fn on_session_closed(&self, session_id: &str, _reason: &str) {
        let mut current = self.shared.session.lock().await;
        if current.as_deref() == Some(session_id) {
            log::warn!("UIM session {session_id} closed");
            current.take();
            drop(current);
            self.clear_cache().await;
            self.shared.changed.notify_waiters();
            // Explicit CLI close must remove the virtual card, otherwise the
            // modem keeps talking to a dead session and never falls back to
            // the physical SIM inserted in this phone.
            self.send_event(UimEvent::simple(EventKind::CardRemoved));
            self.send_event(UimEvent::simple(EventKind::ConnUnavailable));
        }
    }
}

async fn modem_worker<M: UimModem>(modem: Arc<M>, mut commands: mpsc::UnboundedReceiver<ModemCommand>) {
    while let Some(command) = commands.recv().await {
        let result = match command {
            ModemCommand::Event(event) => modem.send_event(&event),
            ModemCommand::ApduResponse { status, response } => {
                modem.send_apdu_response(status, &response)
            }
        };
        if let Err(err) = result {
            log::warn!("UIM HAL send failed: {err}");
        }
    }
}
