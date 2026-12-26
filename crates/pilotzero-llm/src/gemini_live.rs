//! Full-duplex Gemini Live WebSocket client (`gemini-live-1` / `gemini-live-duplex-1`)
//! strictly matching Google's `v1beta` `BidiGenerateContent` schema:
//! - Endpoint: `wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent`
//! - First frame MUST be `setup`; media streaming gates on `setupComplete`
//! - Includes `sessionResumption: { handle }` (NEVER `transparent: true`)
//! - Always declares tools in initial `setup` alongside `thinkingConfig.thinkingLevel`
//! - Handles `sessionResumptionUpdate`, `goAway` (`timeLeft`), and transient `1011` close reconnects
//! - Uses discrete `realtimeInput.audio` / `realtimeInput.video` stream fields

use crate::schema::{build_system_prompt, enforce_guide_mode_filter, gemini_live_tools};
use crate::LlmError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use pilotzero_core::{ActionCommand, AgentMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

const GEMINI_LIVE_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    #[default]
    Minimal,
    Low,
    Medium,
}

impl ThinkingLevel {
    pub fn as_api_str(self) -> &'static str {
        match self {
            ThinkingLevel::Minimal => "MINIMAL",
            ThinkingLevel::Low => "LOW",
            ThinkingLevel::Medium => "MEDIUM",
        }
    }
}

/// Tracks resumable session handle state across `sessionResumptionUpdate` and `goAway`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumptionState {
    pub handle: Option<String>,
    pub resumable: bool,
    pub go_away_time_left: Option<String>,
    pub needs_reconnect: bool,
}

impl ResumptionState {
    pub fn apply_update(&mut self, new_handle: Option<String>, resumable: bool) {
        self.resumable = resumable;
        if resumable {
            if let Some(h) = new_handle.filter(|s| !s.trim().is_empty()) {
                self.handle = Some(h);
            }
        }
    }

    pub fn apply_go_away(&mut self, time_left: Option<String>) {
        self.go_away_time_left = time_left;
        self.needs_reconnect = true;
    }

    pub fn take_reconnect_handle(&mut self) -> Option<String> {
        self.needs_reconnect = false;
        self.go_away_time_left = None;
        if self.resumable {
            self.handle.clone()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct LiveSessionConfig {
    pub api_key: String,
    pub model: String,
    pub mode: AgentMode,
    pub custom_instructions: String,
    pub thinking_level: ThinkingLevel,
    pub resumption_handle: Option<String>,
}

impl LiveSessionConfig {
    pub fn new(api_key: String, model: impl Into<String>, mode: AgentMode) -> Self {
        Self {
            api_key,
            model: model.into(),
            mode,
            custom_instructions: String::new(),
            thinking_level: ThinkingLevel::Minimal,
            resumption_handle: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum LiveInboundEvent {
    Ready,
    TextDelta(String),
    InputTranscription(String),
    OutputTranscription(String),
    AudioPcm24k(Vec<u8>),
    ToolActions {
        call_id: String,
        reasoning: String,
        actions: Vec<ActionCommand>,
    },
    ToolCallCancellation(Vec<String>),
    SessionResumption {
        handle: Option<String>,
        resumable: bool,
    },
    GoAway {
        time_left: Option<String>,
        reconnect_handle: Option<String>,
    },
    ReconnectRequested {
        reason: String,
        handle: Option<String>,
    },
    Interrupted,
    TurnComplete,
    Closed(String),
}

#[derive(Debug)]
enum LiveOutbound {
    TextTurn(String),
    JpegFrame(Vec<u8>),
    AudioPcm16k(Vec<u8>),
    AudioStreamEnd,
    ToolResponse {
        call_id: String,
        name: String,
        ok: bool,
        detail: String,
    },
    Close,
}

/// Async handle to a lazy, resumable full-duplex Gemini Live WebSocket session.
#[derive(Debug, Clone)]
pub struct GeminiLiveClient {
    out_tx: mpsc::Sender<LiveOutbound>,
    setup_ready: Arc<AtomicBool>,
    resumption: Arc<RwLock<ResumptionState>>,
}

impl GeminiLiveClient {
    /// Connects to Gemini Live `v1beta` `BidiGenerateContent`, sends the required initial
    /// `setup` message (with `sessionResumption` and tools), and gates media on `setupComplete`.
    pub async fn connect(
        config: LiveSessionConfig,
        in_tx: mpsc::Sender<LiveInboundEvent>,
    ) -> Result<Self, LlmError> {
        if config.api_key.trim().is_empty() {
            return Err(LlmError::MissingApiKey("Gemini Live".into()));
        }
        let ws_url = format!("{GEMINI_LIVE_WS_BASE}?key={}", config.api_key);
        Self::connect_with_url(&ws_url, config, in_tx).await
    }

    /// Connects to an explicit WebSocket URL (used for loopback mock E2E testing or proxies).
    pub async fn connect_with_url(
        ws_url: &str,
        config: LiveSessionConfig,
        in_tx: mpsc::Sender<LiveInboundEvent>,
    ) -> Result<Self, LlmError> {
        let (ws_stream, _) = connect_async(ws_url)
            .await
            .map_err(|e| LlmError::WebSocket(e.to_string()))?;
        let (mut write, mut read) = ws_stream.split();

        let setup_msg = build_setup_message(&config);
        write
            .send(Message::Text(setup_msg.to_string()))
            .await
            .map_err(|e| LlmError::WebSocket(format!("setup send failed: {e}")))?;

        let (out_tx, mut out_rx) = mpsc::channel::<LiveOutbound>(16);
        let setup_ready = Arc::new(AtomicBool::new(false));
        let setup_notify = Arc::new(Notify::new());
        let resumption = Arc::new(RwLock::new(ResumptionState {
            handle: config.resumption_handle.clone(),
            resumable: config.resumption_handle.is_some(),
            ..Default::default()
        }));
        let mode = config.mode;

        // Writer actor: drops real-time media before `setupComplete`; waits for discrete turns.
        let writer_ready = Arc::clone(&setup_ready);
        let writer_notify = Arc::clone(&setup_notify);
        tokio::spawn(async move {
            while let Some(cmd) = out_rx.recv().await {
                if matches!(cmd, LiveOutbound::Close) {
                    let _ = write.send(Message::Close(None)).await;
                    break;
                }
                if !writer_ready.load(Ordering::Acquire) {
                    if matches!(cmd, LiveOutbound::JpegFrame(_) | LiveOutbound::AudioPcm16k(_)) {
                        continue;
                    }
                    writer_notify.notified().await;
                }
                let payload = encode_outbound_message(cmd);
                if let Err(e) = write.send(Message::Text(payload.to_string())).await {
                    warn!("Gemini Live writer error: {e}");
                    break;
                }
            }
        });

        // Reader actor: parses tool calls, audio, sessionResumptionUpdate, goAway, and 1011 close.
        let reader_ready = Arc::clone(&setup_ready);
        let reader_notify = Arc::clone(&setup_notify);
        let reader_resumption = Arc::clone(&resumption);
        tokio::spawn(async move {
            while let Some(msg) = read.next().await {
                match msg {
                    Ok(Message::Text(txt)) => {
                        handle_server_json(
                            &txt,
                            mode,
                            &in_tx,
                            &reader_ready,
                            &reader_notify,
                            &reader_resumption,
                        )
                        .await;
                    }
                    Ok(Message::Binary(bin)) => {
                        if let Ok(txt) = String::from_utf8(bin) {
                            handle_server_json(
                                &txt,
                                mode,
                                &in_tx,
                                &reader_ready,
                                &reader_notify,
                                &reader_resumption,
                            )
                            .await;
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        let code = frame.as_ref().map(|f| f.code);
                        let reason = frame.map(|f| f.reason.to_string()).unwrap_or_default();
                        if code == Some(CloseCode::Error) {
                            let handle = reader_resumption
                                .write()
                                .ok()
                                .and_then(|mut s| s.take_reconnect_handle());
                            info!("Gemini Live transient 1011 close; requesting reconnect");
                            let _ = in_tx
                                .send(LiveInboundEvent::ReconnectRequested {
                                    reason: format!("transient server error (1011): {reason}"),
                                    handle,
                                })
                                .await;
                        } else {
                            let _ = in_tx.send(LiveInboundEvent::Closed(reason)).await;
                        }
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let handle = reader_resumption
                            .write()
                            .ok()
                            .and_then(|mut s| s.take_reconnect_handle());
                        let _ = in_tx
                            .send(LiveInboundEvent::ReconnectRequested {
                                reason: format!("stream error: {e}"),
                                handle,
                            })
                            .await;
                        break;
                    }
                }
            }
        });

        Ok(Self {
            out_tx,
            setup_ready,
            resumption,
        })
    }

    pub fn is_ready(&self) -> bool {
        self.setup_ready.load(Ordering::Acquire)
    }

    pub fn latest_resumption_handle(&self) -> Option<String> {
        self.resumption.read().ok().and_then(|s| s.handle.clone())
    }

    pub async fn send_text_turn(&self, text: String) -> Result<(), LlmError> {
        self.out_tx
            .send(LiveOutbound::TextTurn(text))
            .await
            .map_err(|_| LlmError::WebSocket("live session closed".into()))
    }

    pub fn try_send_jpeg_frame(&self, jpeg: Vec<u8>) {
        if !self.setup_ready.load(Ordering::Acquire) {
            return;
        }
        let _ = self.out_tx.try_send(LiveOutbound::JpegFrame(jpeg));
    }

    pub fn try_send_pcm16_audio(&self, pcm16: Vec<u8>) {
        if !self.setup_ready.load(Ordering::Acquire) {
            return;
        }
        let _ = self.out_tx.try_send(LiveOutbound::AudioPcm16k(pcm16));
    }

    pub async fn send_audio_stream_end(&self) -> Result<(), LlmError> {
        if !self.setup_ready.load(Ordering::Acquire) {
            return Ok(());
        }
        self.out_tx
            .send(LiveOutbound::AudioStreamEnd)
            .await
            .map_err(|_| LlmError::WebSocket("live session closed".into()))
    }

    pub async fn send_tool_response(
        &self,
        call_id: String,
        ok: bool,
        detail: String,
    ) -> Result<(), LlmError> {
        self.out_tx
            .send(LiveOutbound::ToolResponse {
                call_id,
                name: "execute_actions".into(),
                ok,
                detail,
            })
            .await
            .map_err(|_| LlmError::WebSocket("live session closed".into()))
    }

    pub async fn close(&self) {
        let _ = self.out_tx.send(LiveOutbound::Close).await;
    }
}

/// Builds the initial `BidiGenerateContent` `setup` payload.
/// Note: NEVER sets `sessionResumption.transparent` (rejected by `gemini-live-1`).
pub fn build_setup_message(config: &LiveSessionConfig) -> Value {
    let mut session_resumption = serde_json::Map::new();
    if let Some(handle) = config.resumption_handle.as_deref().filter(|s| !s.trim().is_empty()) {
        session_resumption.insert("handle".into(), Value::String(handle.to_string()));
    }

    json!({
        "setup": {
            "model": format!("models/{}", config.model),
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "thinkingConfig": {
                    "thinkingLevel": config.thinking_level.as_api_str()
                },
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": "Aoede"
                        }
                    }
                }
            },
            "systemInstruction": {
                "parts": [{ "text": build_system_prompt(config.mode, &config.custom_instructions) }]
            },
            "tools": gemini_live_tools(),
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
            "sessionResumption": Value::Object(session_resumption)
        }
    })
}

fn encode_outbound_message(cmd: LiveOutbound) -> Value {
    match cmd {
        LiveOutbound::TextTurn(text) => json!({
            "clientContent": {
                "turns": [{
                    "role": "user",
                    "parts": [{ "text": text }]
                }],
                "turnComplete": true
            }
        }),
        LiveOutbound::JpegFrame(jpeg) => json!({
            "realtimeInput": {
                "video": {
                    "mimeType": "image/jpeg",
                    "data": BASE64.encode(jpeg)
                }
            }
        }),
        LiveOutbound::AudioPcm16k(pcm) => json!({
            "realtimeInput": {
                "audio": {
                    "mimeType": "audio/pcm;rate=16000",
                    "data": BASE64.encode(pcm)
                }
            }
        }),
        LiveOutbound::AudioStreamEnd => json!({
            "realtimeInput": {
                "audioStreamEnd": true
            }
        }),
        LiveOutbound::ToolResponse {
            call_id,
            name,
            ok,
            detail,
        } => json!({
            "toolResponse": {
                "functionResponses": [{
                    "id": call_id,
                    "name": name,
                    "response": {
                        "output": {
                            "ok": ok,
                            "detail": detail
                        }
                    }
                }]
            }
        }),
        LiveOutbound::Close => json!({}),
    }
}

async fn handle_server_json(
    raw: &str,
    mode: AgentMode,
    tx: &mpsc::Sender<LiveInboundEvent>,
    setup_ready: &AtomicBool,
    setup_notify: &Notify,
    resumption: &Arc<RwLock<ResumptionState>>,
) {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        debug!("ignoring non-JSON Gemini Live frame");
        return;
    };

    if val.get("setupComplete").is_some() {
        setup_ready.store(true, Ordering::Release);
        setup_notify.notify_waiters();
        let _ = tx.send(LiveInboundEvent::Ready).await;
        return;
    }

    if let Some(update) = val.get("sessionResumptionUpdate") {
        let new_handle = update
            .get("newHandle")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let resumable = update
            .get("resumable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Ok(mut state) = resumption.write() {
            state.apply_update(new_handle.clone(), resumable);
        }
        let _ = tx
            .send(LiveInboundEvent::SessionResumption {
                handle: new_handle,
                resumable,
            })
            .await;
    }

    if let Some(go_away) = val.get("goAway") {
        let time_left = go_away
            .get("timeLeft")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let reconnect_handle = resumption.write().ok().and_then(|mut s| {
            s.apply_go_away(time_left.clone());
            s.take_reconnect_handle()
        });
        let _ = tx
            .send(LiveInboundEvent::GoAway {
                time_left,
                reconnect_handle,
            })
            .await;
    }

    if let Some(sc) = val.get("serverContent") {
        if sc.get("interrupted").and_then(Value::as_bool).unwrap_or(false) {
            let _ = tx.send(LiveInboundEvent::Interrupted).await;
        }
        if let Some(txt) = sc.pointer("/inputTranscription/text").and_then(Value::as_str) {
            let _ = tx
                .send(LiveInboundEvent::InputTranscription(txt.to_string()))
                .await;
        }
        if let Some(txt) = sc.pointer("/outputTranscription/text").and_then(Value::as_str) {
            let _ = tx
                .send(LiveInboundEvent::OutputTranscription(txt.to_string()))
                .await;
        }
        if let Some(parts) = sc.pointer("/modelTurn/parts").and_then(Value::as_array) {
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    let _ = tx.send(LiveInboundEvent::TextDelta(text.to_string())).await;
                }
                if let Some(b64) = part.pointer("/inlineData/data").and_then(Value::as_str) {
                    if let Ok(pcm) = BASE64.decode(b64) {
                        let _ = tx.send(LiveInboundEvent::AudioPcm24k(pcm)).await;
                    }
                }
            }
        }
        if sc.get("turnComplete").and_then(Value::as_bool).unwrap_or(false) {
            let _ = tx.send(LiveInboundEvent::TurnComplete).await;
        }
    }

    if let Some(ids) = val.pointer("/toolCallCancellation/ids").and_then(Value::as_array) {
        let cancelled: Vec<String> = ids
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        if !cancelled.is_empty() {
            let _ = tx
                .send(LiveInboundEvent::ToolCallCancellation(cancelled))
                .await;
        }
    }

    if let Some(calls) = val.pointer("/toolCall/functionCalls").and_then(Value::as_array) {
        for call in calls {
            let call_id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("call-0")
                .to_string();
            let args = call.get("args").cloned().unwrap_or(json!({}));
            let reasoning = args
                .get("reasoning")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(actions_val) = args.get("actions") {
                if let Ok(actions) =
                    serde_json::from_value::<Vec<ActionCommand>>(actions_val.clone())
                {
                    let filtered = enforce_guide_mode_filter(actions, mode);
                    let _ = tx
                        .send(LiveInboundEvent::ToolActions {
                            call_id,
                            reasoning,
                            actions: filtered,
                        })
                        .await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_schema_matches_v1beta_bidi_generate_content() {
        assert!(GEMINI_LIVE_WS_BASE.contains("v1beta.GenerativeService.BidiGenerateContent"));
        let setup = build_setup_message(&LiveSessionConfig {
            api_key: "test".into(),
            model: "gemini-live-1".into(),
            mode: AgentMode::Act,
            custom_instructions: String::new(),
            thinking_level: ThinkingLevel::Minimal,
            resumption_handle: Some("handle-abc".into()),
        });
        assert_eq!(
            setup.pointer("/setup/model").and_then(Value::as_str),
            Some("models/gemini-live-1")
        );
        assert_eq!(
            setup
                .pointer("/setup/sessionResumption/handle")
                .and_then(Value::as_str),
            Some("handle-abc")
        );
        // MUST NEVER include `transparent` for gemini-live-1.
        assert!(setup.pointer("/setup/sessionResumption/transparent").is_none());
        assert_eq!(
            setup
                .pointer("/setup/generationConfig/thinkingConfig/thinkingLevel")
                .and_then(Value::as_str),
            Some("MINIMAL")
        );
        assert!(setup.pointer("/setup/tools/0/functionDeclarations").is_some());

        let video = encode_outbound_message(LiveOutbound::JpegFrame(vec![0xFF, 0xD8]));
        assert_eq!(
            video
                .pointer("/realtimeInput/video/mimeType")
                .and_then(Value::as_str),
            Some("image/jpeg")
        );
        assert!(video.pointer("/realtimeInput/mediaChunks").is_none());

        let audio = encode_outbound_message(LiveOutbound::AudioPcm16k(vec![0, 0]));
        assert_eq!(
            audio
                .pointer("/realtimeInput/audio/mimeType")
                .and_then(Value::as_str),
            Some("audio/pcm;rate=16000")
        );

        let tool_resp = encode_outbound_message(LiveOutbound::ToolResponse {
            call_id: "call_1".into(),
            name: "execute_actions".into(),
            ok: true,
            detail: "ok".into(),
        });
        assert_eq!(
            tool_resp
                .pointer("/toolResponse/functionResponses/0/response/output/ok")
                .and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn resumption_and_go_away_transition_state_cleanly() {
        let mut state = ResumptionState::default();
        state.apply_update(Some("tok_1".into()), false);
        assert_eq!(state.handle, None);

        state.apply_update(Some("tok_2".into()), true);
        assert_eq!(state.handle.as_deref(), Some("tok_2"));

        state.apply_go_away(Some("45s".into()));
        assert!(state.needs_reconnect);
        assert_eq!(state.take_reconnect_handle().as_deref(), Some("tok_2"));
        assert!(!state.needs_reconnect);
    }
}
