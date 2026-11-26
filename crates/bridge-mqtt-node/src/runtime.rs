//! Unified MQTT node runtime.
//!
//! Every node runs the same loop: announce its cards, discover cards by id,
//! bind a session to one specific card, and route APDU/control messages to
//! that card's backend. No server/client mode switch exists.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bridge_mqtt_protocol::{
    from_json, random_id, to_json, validate_node_id, Capability, CardId, CardSpec, ControlAction,
    Envelope, NodeId, Payload, SessionId, TopicError, TopicRef, Topics, BROADCAST,
};
use rumqttc::{
    AsyncClient, Event, EventLoop, Incoming, LastWill, MqttOptions, ProxyAuth, ProxyType, QoS,
    Transport,
};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::backend::{CardBackend, CardInfo, UimFrontend};

#[derive(Clone, Debug)]
pub struct Config {
    pub node_id: String,
    pub topics: Topics,
    pub broker_host: String,
    pub broker_port: u16,
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    pub keep_alive_secs: u64,
    pub proxy: Option<ProxyConfig>,
    pub apdu_qos0: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProxyConfig {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Offered,
    Active,
    Closed,
}

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub peer: NodeId,
    pub card_id: Option<CardId>,
    pub state: SessionState,
}

#[derive(Clone, Debug)]
pub struct OfferInfo {
    pub request_id: String,
    pub offer_id: String,
    pub peer: NodeId,
    pub card_id: CardId,
    pub spec: CardSpec,
}

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("MQTT client: {0}")]
    Mqtt(#[from] rumqttc::ClientError),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("topic: {0}")]
    Topic(#[from] TopicError),
    #[error("{0}")]
    Other(String),
}

#[derive(Clone)]
pub struct Node {
    cfg: Config,
    client: AsyncClient,
    cards: Arc<BTreeMap<CardId, Arc<dyn CardBackend>>>,
    frontend: Arc<dyn UimFrontend>,
    sessions: Arc<Mutex<HashMap<SessionId, SessionInfo>>>,
    offers: Arc<Mutex<HashMap<String, OfferInfo>>>,
    seen: Arc<Mutex<HashSet<String>>>,
    eventloop: Arc<Mutex<Option<EventLoop>>>,
    seq: Arc<AtomicU64>,
}

fn spec_from_info(card_id: &str, info: &CardInfo) -> CardSpec {
    CardSpec {
        card_id: card_id.to_string(),
        slot: info.slot,
        aid: info.aid.clone(),
        atr: info.atr.clone(),
        channel: info.channel,
    }
}

impl Node {
    pub fn new(
        cfg: Config,
        cards: BTreeMap<CardId, Arc<dyn CardBackend>>,
        frontend: Arc<dyn UimFrontend>,
    ) -> Result<Self, NodeError> {
        validate_node_id(&cfg.node_id)?;
        let mut options = MqttOptions::new(cfg.node_id.clone(), &cfg.broker_host, cfg.broker_port);
        options.set_keep_alive(Duration::from_secs(cfg.keep_alive_secs));
        // A persistent session lets the broker queue QoS 1 messages sent
        // while a node is temporarily offline.
        options.set_clean_session(false);
        // Retained empty payload clears presence if the node drops offline.
        let will_topic = cfg.topics.announce_topic(&cfg.node_id)?;
        options.set_last_will(LastWill::new(
            will_topic,
            Vec::new(),
            QoS::AtLeastOnce,
            true,
        ));
        if cfg.tls {
            options.set_transport(Transport::tls_with_default_config());
        }
        if let Some(proxy) = &cfg.proxy {
            let auth = match (&proxy.username, &proxy.password) {
                (Some(username), Some(password)) => ProxyAuth::Basic {
                    username: username.clone(),
                    password: password.clone(),
                },
                _ => ProxyAuth::None,
            };
            options.set_proxy(rumqttc::Proxy {
                ty: ProxyType::Http,
                auth,
                addr: proxy.host.clone(),
                port: proxy.port,
            });
        }
        if let (Some(user), Some(password)) = (&cfg.username, &cfg.password) {
            options.set_credentials(user, password);
        }
        let (client, eventloop) = AsyncClient::new(options, 64);

        Ok(Self {
            cfg,
            client,
            cards: Arc::new(cards),
            frontend,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            offers: Arc::new(Mutex::new(HashMap::new())),
            seen: Arc::new(Mutex::new(HashSet::new())),
            eventloop: Arc::new(Mutex::new(Some(eventloop))),
            seq: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Handle used by a frontend to drive the protocol explicitly.
    pub fn control(&self) -> NodeControl {
        NodeControl {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            cards: self.cards.clone(),
            sessions: self.sessions.clone(),
            offers: self.offers.clone(),
            seq: self.seq.clone(),
            frontend: self.frontend.clone(),
        }
    }

    pub async fn offers(&self) -> Vec<OfferInfo> {
        self.offers.lock().await.values().cloned().collect()
    }

    pub async fn sessions(&self) -> Vec<(SessionId, SessionInfo)> {
        self.sessions
            .lock()
            .await
            .iter()
            .map(|(id, info)| (id.clone(), info.clone()))
            .collect()
    }

    pub async fn local_cards(&self) -> Vec<CardSpec> {
        let mut specs = Vec::new();
        for (id, card) in self.cards.iter() {
            specs.push(spec_from_info(id, &card.info().await));
        }
        specs
    }

    async fn subscribe_topics(&self) -> Result<(), NodeError> {
        for topic in self.cfg.topics.subscriptions(&self.cfg.node_id)? {
            self.client.subscribe(topic, QoS::AtLeastOnce).await?;
        }
        Ok(())
    }

    pub async fn run(&self) -> Result<(), NodeError> {
        self.subscribe_topics().await?;

        let mut capabilities = self.frontend.capabilities();
        if !self.cards.is_empty() && !capabilities.contains(&Capability::CardProvider) {
            capabilities.push(Capability::CardProvider);
        }
        if !capabilities.contains(&Capability::UimConsumer)
            && capabilities.contains(&Capability::Controller)
        {
            capabilities.push(Capability::UimConsumer);
        }
        let mut card_specs = Vec::new();
        for (id, card) in self.cards.iter() {
            card_specs.push(spec_from_info(id, &card.info().await));
        }
        let announce = Payload::Announce {
            capabilities,
            cards: card_specs.clone(),
        };
        let announce_topic = self.cfg.topics.announce_topic(&self.cfg.node_id)?;
        self.publish(&announce_topic, announce.clone(), BROADCAST, true)
            .await?;
        log::info!(
            "node {} announced {} card(s)",
            self.cfg.node_id,
            card_specs.len()
        );

        let refresher = self.clone();
        let refresh_topic = announce_topic.clone();
        let refresh_payload = announce.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let _ = refresher
                    .publish(&refresh_topic, refresh_payload.clone(), BROADCAST, true)
                    .await;
            }
        });

        let mut guard = self.eventloop.lock().await;
        let eventloop = guard
            .as_mut()
            .ok_or_else(|| NodeError::Other("event loop already started".into()))?;
        let mut last_conn_err: Option<(String, Instant)> = None;
        loop {
            match eventloop.poll().await {
                Ok(Event::Incoming(Incoming::Publish(publish))) => {
                    self.handle_publish(&publish.topic, &publish.payload).await;
                }
                Ok(Event::Incoming(Incoming::ConnAck(connack))) => {
                    log::info!("MQTT connected: {connack:?}");
                    if let Err(err) = self.subscribe_topics().await {
                        log::warn!("resubscribe failed: {err}");
                    }
                    // The LWT clears our retained presence on disconnect, so
                    // restore it as soon as the broker is reachable again.
                    if let Err(err) = self
                        .publish(&announce_topic, announce.clone(), BROADCAST, true)
                        .await
                    {
                        log::warn!("reannounce after reconnect failed: {err}");
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    // A dead cellular link can emit the same error every second.
                    // Keep the retry cadence but avoid flooding the log.
                    let text = err.to_string();
                    let now = Instant::now();
                    let loggable = match &last_conn_err {
                        Some((prev, at)) => {
                            prev != &text || now.duration_since(*at) >= Duration::from_secs(10)
                        }
                        None => true,
                    };
                    if loggable {
                        log::warn!("MQTT connection event: {text}");
                        last_conn_err = Some((text, now));
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    pub(crate) async fn publish(
        &self,
        topic: &str,
        payload: Payload,
        to: &str,
        retain: bool,
    ) -> Result<Envelope, NodeError> {
        self.publish_with_qos(topic, payload, to, retain, QoS::AtLeastOnce)
            .await
    }

    async fn publish_with_qos(
        &self,
        topic: &str,
        payload: Payload,
        to: &str,
        retain: bool,
        qos: QoS,
    ) -> Result<Envelope, NodeError> {
        let envelope = Envelope::new(&self.cfg.node_id, to, payload);
        self.client
            .publish(topic, qos, retain, to_json(&envelope)?)
            .await?;
        Ok(envelope)
    }

    fn apdu_qos(&self, payload: &Payload) -> QoS {
        if self.cfg.apdu_qos0 && matches!(payload, Payload::ApduReq { .. } | Payload::ApduResp { .. })
        {
            QoS::AtMostOnce
        } else {
            QoS::AtLeastOnce
        }
    }

    async fn send_to(&self, to: &str, payload: Payload) -> Result<Envelope, NodeError> {
        let topic = self
            .cfg
            .topics
            .direct_topic(to, payload.session_id())?;
        let qos = self.apdu_qos(&payload);
        self.publish_with_qos(&topic, payload, to, false, qos).await
    }

    async fn card_for_session(&self, session_id: &str) -> Option<Arc<dyn CardBackend>> {
        let card_id = self
            .sessions
            .lock()
            .await
            .get(session_id)
            .and_then(|session| session.card_id.clone())?;
        self.cards.get(&card_id).cloned()
    }

    pub(crate) async fn handle_publish(&self, topic: &str, bytes: &[u8]) {
        let parsed = match self.cfg.topics.parse(topic) {
            Ok(parsed) => parsed,
            Err(err) => {
                log::warn!("unexpected topic {topic:?}: {err}");
                return;
            }
        };
        if bytes.is_empty() {
            if matches!(parsed, TopicRef::Presence { .. }) {
                log::debug!("presence cleared on {topic}");
            } else {
                log::warn!("empty message on {topic}");
            }
            return;
        }
        let text = String::from_utf8_lossy(bytes);
        let envelope = match from_json(&text) {
            Ok(envelope) => envelope,
            Err(err) => {
                log::warn!("bad JSON on {topic}: {err}");
                return;
            }
        };
        if let Err(err) = parsed.validate(&envelope, &self.cfg.node_id) {
            log::warn!("dropping message on {topic}: {err}");
            return;
        }
        if !self.record_seen(&envelope.id).await {
            return;
        }

        match &envelope.payload {
            Payload::Announce { cards, .. } => {
                for spec in cards {
                    let info = CardInfo {
                        slot: spec.slot,
                        aid: spec.aid.clone(),
                        atr: spec.atr.clone(),
                        channel: spec.channel,
                    };
                    self.frontend.on_peer(&envelope.from, &info).await;
                }
            }
            Payload::Discover {
                request_id,
                needs,
                card_id,
                aid,
            } => {
                if !needs.contains(&Capability::CardProvider) || envelope.from == self.cfg.node_id {
                    return;
                }
                for (id, card) in self.cards.iter() {
                    if card_id.as_ref().is_some_and(|wanted| wanted != id) {
                        continue;
                    }
                    let info = card.info().await;
                    if aid
                        .as_ref()
                        .is_some_and(|wanted| !wanted.is_empty() && wanted != &info.aid)
                    {
                        continue;
                    }
                    let spec = spec_from_info(id, &info);
                    let offer = Payload::Offer {
                        request_id: request_id.clone(),
                        offer_id: random_id(),
                        card_id: id.clone(),
                        spec,
                    };
                    if let Err(err) = self.send_to(&envelope.from, offer).await {
                        log::warn!("offer failed: {err}");
                    }
                }
            }
            Payload::Offer {
                request_id,
                offer_id,
                card_id,
                spec,
            } => {
                self.offers.lock().await.insert(
                    offer_id.clone(),
                    OfferInfo {
                        request_id: request_id.clone(),
                        offer_id: offer_id.clone(),
                        peer: envelope.from.clone(),
                        card_id: card_id.clone(),
                        spec: spec.clone(),
                    },
                );
                let info = CardInfo {
                    slot: spec.slot,
                    aid: spec.aid.clone(),
                    atr: spec.atr.clone(),
                    channel: spec.channel,
                };
                self.frontend.on_peer(&envelope.from, &info).await;
            }
            Payload::SessionOpen {
                session_id,
                card_id,
                ..
            } => {
                let Some(card) = self.cards.get(card_id).cloned() else {
                    let reject = Payload::SessionReject {
                        session_id: session_id.clone(),
                        reason: format!("card {card_id} not found"),
                    };
                    let _ = self.send_to(&envelope.from, reject).await;
                    return;
                };
                let info = card.info().await;
                self.sessions.lock().await.insert(
                    session_id.clone(),
                    SessionInfo {
                        peer: envelope.from.clone(),
                        card_id: Some(card_id.clone()),
                        state: SessionState::Active,
                    },
                );
                let accept = Payload::SessionAccept {
                    session_id: session_id.clone(),
                    card_id: card_id.clone(),
                    spec: spec_from_info(card_id, &info),
                };
                if let Err(err) = self.send_to(&envelope.from, accept).await {
                    log::warn!("session accept failed: {err}");
                }
            }
            Payload::SessionAccept {
                session_id,
                card_id,
                spec,
            } => {
                if let Some(session) = self.sessions.lock().await.get_mut(session_id) {
                    session.state = SessionState::Active;
                    session.card_id = Some(card_id.clone());
                }
                let info = CardInfo {
                    slot: spec.slot,
                    aid: spec.aid.clone(),
                    atr: spec.atr.clone(),
                    channel: spec.channel,
                };
                self.frontend.on_session_ready(session_id, &info).await;
            }
            Payload::SessionReject { session_id, reason } => {
                self.sessions.lock().await.remove(session_id);
                log::warn!("session {session_id} rejected: {reason}");
            }
            Payload::ApduReq {
                session_id,
                seq,
                apdu,
            } => {
                let peer = self
                    .sessions
                    .lock()
                    .await
                    .get(session_id)
                    .map(|session| session.peer.clone());
                let Some(_peer) = peer else {
                    let response = Payload::ApduResp {
                        session_id: session_id.clone(),
                        seq: *seq,
                        response: String::new(),
                        error: Some("unknown session".into()),
                    };
                    let _ = self.send_to(&envelope.from, response).await;
                    return;
                };
                let card = self.card_for_session(session_id).await;
                let node = self.clone();
                let session_id = session_id.clone();
                let seq = *seq;
                let apdu_hex = apdu.clone();
                let from = envelope.from.clone();
                let eid = envelope.id.clone();
                let ets = envelope.ts;
                log::info!(
                    "APDU_TRACE MQTT_REQ_RX node={} from={} session={} seq={} eid={} ets={} apdu={}",
                    node.cfg.node_id,
                    from,
                    session_id,
                    seq,
                    eid,
                    ets,
                    apdu_hex
                );
                tokio::spawn(async move {
                    let response = match card {
                        Some(card) => match hex::decode(&apdu_hex) {
                            Ok(bytes) => match card.transmit(&bytes).await {
                                Ok(data) => Payload::ApduResp {
                                    session_id: session_id.clone(),
                                    seq,
                                    response: data.iter().map(|b| format!("{b:02X}")).collect(),
                                    error: None,
                                },
                                Err(err) => Payload::ApduResp {
                                    session_id: session_id.clone(),
                                    seq,
                                    response: String::new(),
                                    error: Some(err),
                                },
                            },
                            Err(err) => Payload::ApduResp {
                                session_id: session_id.clone(),
                                seq,
                                response: String::new(),
                                error: Some(format!("bad APDU hex: {err}")),
                            },
                        },
                        None => Payload::ApduResp {
                            session_id: session_id.clone(),
                            seq,
                            response: String::new(),
                            error: Some("card not found".into()),
                        },
                    };
                    match node.send_to(&from, response).await {
                        Ok(resp_env) => log::info!(
                            "APDU_TRACE MQTT_RESP_TX node={} to={} session={} seq={} eid={} ets={} resp_eid={} resp_ets={}",
                            node.cfg.node_id,
                            resp_env.to,
                            session_id,
                            seq,
                            eid,
                            ets,
                            resp_env.id,
                            resp_env.ts
                        ),
                        Err(err) => log::warn!("APDU response publish failed: {err}"),
                    }
                });
            }
            Payload::ApduResp {
                session_id,
                seq,
                response,
                error,
            } => {
                log::info!(
                    "APDU_TRACE MQTT_RESP_RX node={} from={} session={} seq={} eid={} ets={} resp={} err={:?}",
                    self.cfg.node_id,
                    envelope.from,
                    session_id,
                    seq,
                    envelope.id,
                    envelope.ts,
                    response,
                    error
                );
                match error {
                    Some(err) => {
                        log::warn!("APDU {session_id}/{seq} failed: {err}");
                        self.frontend.on_apdu_error(session_id, *seq, err).await;
                    }
                    None => match hex::decode(response) {
                        Ok(bytes) => {
                            self.frontend
                                .on_apdu_response(session_id, *seq, &bytes)
                                .await
                        }
                        Err(err) => log::warn!("bad APDU response hex: {err}"),
                    },
                }
            }
            Payload::ControlReq {
                session_id,
                seq,
                action,
            } => {
                let card = self.card_for_session(session_id).await;
                let result = match card {
                    Some(card) => card.control(action.clone()).await,
                    None => Err("card not found".into()),
                };
                self.frontend.on_event(session_id, action.clone()).await;
                let response = Payload::ControlResp {
                    session_id: session_id.clone(),
                    seq: *seq,
                    action: action.clone(),
                    error: result.err(),
                };
                if let Err(err) = self.send_to(&envelope.from, response).await {
                    log::warn!("control response publish failed: {err}");
                }
            }
            Payload::ControlResp {
                session_id,
                seq,
                action,
                error,
            } => match error {
                Some(err) => log::warn!("control {session_id}/{seq} {action:?} failed: {err}"),
                None => log::debug!("control {session_id}/{seq} {action:?} ok"),
            },
            Payload::Heartbeat { session_id } => {
                if let Some(session) = self.sessions.lock().await.get(session_id) {
                    log::trace!("heartbeat from {} for {}", envelope.from, session.peer);
                }
            }
            Payload::SessionClose { session_id, reason } => {
                self.sessions.lock().await.remove(session_id);
                self.frontend.on_session_closed(session_id, reason).await;
            }
        }
    }

    async fn record_seen(&self, id: &str) -> bool {
        let mut seen = self.seen.lock().await;
        if seen.contains(id) {
            return false;
        }
        if seen.len() > 10_000 {
            seen.clear();
        }
        seen.insert(id.to_string());
        true
    }
}

/// Explicit protocol controls for the application/frontend layer.
#[derive(Clone)]
pub struct NodeControl {
    cfg: Config,
    client: AsyncClient,
    cards: Arc<BTreeMap<CardId, Arc<dyn CardBackend>>>,
    sessions: Arc<Mutex<HashMap<SessionId, SessionInfo>>>,
    offers: Arc<Mutex<HashMap<String, OfferInfo>>>,
    seq: Arc<AtomicU64>,
    frontend: Arc<dyn UimFrontend>,
}

impl NodeControl {
    /// Offers received from card providers, used by frontend auto-binding.
    pub async fn offers(&self) -> Vec<OfferInfo> {
        self.offers.lock().await.values().cloned().collect()
    }

    /// Current sessions, used to avoid opening duplicate card sessions.
    pub async fn sessions(&self) -> Vec<(SessionId, SessionInfo)> {
        self.sessions
            .lock()
            .await
            .iter()
            .map(|(id, info)| (id.clone(), info.clone()))
            .collect()
    }

    async fn send(&self, to: &str, payload: Payload) -> Result<Envelope, NodeError> {
        let topic = self
            .cfg
            .topics
            .direct_topic(to, payload.session_id())?;
        let qos = if self.cfg.apdu_qos0
            && matches!(payload, Payload::ApduReq { .. } | Payload::ApduResp { .. })
        {
            QoS::AtMostOnce
        } else {
            QoS::AtLeastOnce
        };
        let envelope = Envelope::new(&self.cfg.node_id, to, payload);
        self.client
            .publish(topic, qos, false, to_json(&envelope)?)
            .await?;
        Ok(envelope)
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub async fn local_cards(&self) -> Vec<CardSpec> {
        let mut specs = Vec::new();
        for (id, card) in self.cards.iter() {
            specs.push(spec_from_info(id, &card.info().await));
        }
        specs
    }

    /// Broadcast a discovery request; optionally filter by card id or AID.
    pub async fn discover(
        &self,
        card_id: Option<&str>,
        aid: Option<&str>,
    ) -> Result<String, NodeError> {
        let request_id = random_id();
        let envelope = Envelope::new(
            &self.cfg.node_id,
            BROADCAST,
            Payload::Discover {
                request_id: request_id.clone(),
                needs: vec![Capability::CardProvider],
                card_id: card_id.map(str::to_string),
                aid: aid.map(str::to_string),
            },
        );
        self.client
            .publish(
                self.cfg.topics.discover_topic(),
                QoS::AtLeastOnce,
                false,
                to_json(&envelope)?,
            )
            .await?;
        Ok(request_id)
    }

    pub async fn open_session(&self, offer_id: &str) -> Result<SessionId, NodeError> {
        let offer = self
            .offers
            .lock()
            .await
            .get(offer_id)
            .cloned()
            .ok_or_else(|| NodeError::Other(format!("unknown offer {offer_id}")))?;
        let session_id = random_id();
        self.sessions.lock().await.insert(
            session_id.clone(),
            SessionInfo {
                peer: offer.peer.clone(),
                card_id: Some(offer.card_id.clone()),
                state: SessionState::Offered,
            },
        );
        self.send(
            &offer.peer,
            Payload::SessionOpen {
                request_id: offer.request_id,
                offer_id: offer_id.to_string(),
                card_id: offer.card_id,
                session_id: session_id.clone(),
            },
        )
        .await?;
        Ok(session_id)
    }

    async fn session_peer(&self, session_id: &str) -> Result<NodeId, NodeError> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .map(|session| session.peer.clone())
            .ok_or_else(|| NodeError::Other(format!("unknown session {session_id}")))
    }

    pub async fn apdu(&self, session_id: &str, apdu: &[u8]) -> Result<u64, NodeError> {
        let peer = self.session_peer(session_id).await?;
        let seq = self.next_seq();
        let envelope = self
            .send(
                &peer,
                Payload::ApduReq {
                    session_id: session_id.to_string(),
                    seq,
                    apdu: apdu.iter().map(|byte| format!("{byte:02X}")).collect(),
                },
            )
            .await?;
        log::info!(
            "APDU_TRACE MQTT_REQ_TX node={} to={} session={} seq={} eid={} ets={} apdu={}",
            self.cfg.node_id,
            envelope.to,
            session_id,
            seq,
            envelope.id,
            envelope.ts,
            hex::encode(apdu).to_uppercase()
        );
        Ok(seq)
    }

    pub async fn control(&self, session_id: &str, action: ControlAction) -> Result<u64, NodeError> {
        let peer = self.session_peer(session_id).await?;
        let seq = self.next_seq();
        self.send(
            &peer,
            Payload::ControlReq {
                session_id: session_id.to_string(),
                seq,
                action,
            },
        )
        .await?;
        Ok(seq)
    }

    pub async fn close(&self, session_id: &str, reason: &str) -> Result<(), NodeError> {
        let peer = self.session_peer(session_id).await?;
        let result = self
            .send(
                &peer,
                Payload::SessionClose {
                    session_id: session_id.to_string(),
                    reason: reason.to_string(),
                },
            )
            .await;
        self.sessions.lock().await.remove(session_id);
        // A CLI-initiated close must reach the HAL frontend too, so the modem
        // removes the virtual card and can fall back to the local SIM.
        self.frontend.on_session_closed(session_id, reason).await;
        result.map(|_| ())
    }
}
