//! Tokio actor coordinator wiring:
//! - Capture actor (drop-oldest capacity-4 ring channel + dHash differ + ephemeral RAM ring)
//! - Hardware-isolated OS safety monitor (`Esc x 2` kill switch + human preemption)
//! - Hybrid A11y + VLM cascade router (Gemini Live / Gemini Helium / Local OpenAI-compat)
//! - Tier-1 Safety Engine + single-use HMAC Tier-2 Approval gate
//! - Lightweight JSON-only IPC emitter (< 5KB, zero raw frames)

use crate::secrets::{self, SecretSlot};
use pilotzero_a11y::{default_a11y_backend, A11yBackend, ExtractOptions};
use pilotzero_audio::{AudioEngine, AudioEvent, VadConfig};
use pilotzero_capture::{
    default_capture_backend, encode_frame_jpeg, is_per_monitor_v2_dpi, CaptureBackend,
    CaptureOutcome, DHash, DHashDiffer, EncodeOptions, RawFrame, LIVE_MAX_HEIGHT, LIVE_MAX_WIDTH,
};
use pilotzero_core::ring::EphemeralFrameRing;
use pilotzero_core::{
    A11yTree, ActionCommand, ActionObservation, ActionVerifier, AgentMode, AgentSettings,
    AgentState, ApprovalBanner, CoordinateMapper, InputModality, NormalizedRect,
    OverlayAnnotation, OverlayCommand, PhysicalRect, ProviderKind, SessionStateMachine,
    SpeedPreset, TelemetryMetrics, TransitionEvent, UiStateSnapshot, VerificationOutcome,
};
use pilotzero_input::{
    default_input_injector, HumanSafetyMonitor, InputInjector, SafetyFlags, SafetyMonitorEvent,
};
use pilotzero_llm::{
    probe_local_endpoints, pull_ollama_model, AgentProvider, AgentRequest, DiscoveredLocalModel,
    GeminiHeliumProvider, GeminiLiveClient, HybridCascadeRouter, LiveInboundEvent,
    LiveSessionConfig, LocalAudioBridge, LocalOpenAiConfig, LocalOpenAiProvider,
    OllamaPullProgress, ThinkingLevel,
};
use pilotzero_safety::{ActionContext, ApprovalManager, SafetyConfig, SafetyEngine, SafetyVerdict};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, RwLock};
use tracing::{error, info, warn};
use uuid::Uuid;
use zune_jpeg::JpegDecoder;

pub const EVENT_STATE_UPDATE: &str = "pilotzero://state";
pub const EVENT_OVERLAY_CMD: &str = "pilotzero://overlay";
pub const EVENT_OLLAMA_PULL: &str = "pilotzero://ollama-pull";

#[derive(Debug)]
struct CapturePacket {
    jpeg_bytes: Vec<u8>,
    #[allow(dead_code)]
    captured_at_ms: u64,
}

pub struct RuntimeCoordinator {
    pub app: AppHandle,
    capture: Arc<dyn CaptureBackend>,
    a11y: Arc<dyn A11yBackend>,
    injector: Arc<dyn InputInjector>,
    audio: Arc<AudioEngine>,
    safety_flags: Arc<SafetyFlags>,
    safety_monitor: Option<HumanSafetyMonitor>,
    router: Arc<HybridCascadeRouter>,

    settings: Arc<RwLock<AgentSettings>>,
    state_machine: Arc<RwLock<SessionStateMachine>>,
    safety_engine: Arc<RwLock<SafetyEngine>>,
    approvals: Arc<RwLock<ApprovalManager>>,
    frame_ring: Arc<Mutex<EphemeralFrameRing>>,
    history: Arc<RwLock<Vec<String>>>,
    live_session: Arc<RwLock<Option<GeminiLiveClient>>>,
    last_resumption_handle: Arc<RwLock<Option<String>>>,
    cancelled_tool_ids: Arc<RwLock<HashSet<String>>>,
    last_interrupted_at_ms: Arc<AtomicU64>,
    last_server_output_at_ms: Arc<AtomicU64>,
    verifier: Arc<RwLock<ActionVerifier>>,
    pending_recovery_feedback: Arc<RwLock<Option<String>>>,
    pending_recovery_roi_jpeg: Arc<Mutex<Option<Vec<u8>>>>,

    frames_captured: Arc<AtomicU64>,
    frames_dropped_static: Arc<AtomicU64>,
    last_latency_ms: Arc<AtomicU64>,
    capture_ms: Arc<AtomicU64>,
    a11y_ms: Arc<AtomicU64>,
    model_ttft_ms: Arc<AtomicU64>,
    action_ms: Arc<AtomicU64>,
    needs_onboarding: Arc<AtomicBool>,
    capture_running: Arc<AtomicBool>,
    preview_generation: Arc<AtomicU64>,
    modality: Arc<RwLock<InputModality>>,
    status_message: Arc<RwLock<String>>,
    active_window_title: Arc<RwLock<String>>,
    mic_level_bits: Arc<AtomicU64>,
    user_caption: Arc<RwLock<String>>,
    assistant_caption: Arc<RwLock<String>>,
}

impl RuntimeCoordinator {
    pub fn start(app: AppHandle) -> Self {
        let capture: Arc<dyn CaptureBackend> = Arc::from(default_capture_backend());
        let a11y: Arc<dyn A11yBackend> = Arc::from(default_a11y_backend());
        let injector = default_input_injector();
        let initial_settings = AgentSettings::default();
        let safety_flags = Arc::new(SafetyFlags::new(
            initial_settings.human_preemption_distance_px,
            initial_settings.kill_switch_double_esc_ms,
        ));

        let (safety_tx, safety_rx) = mpsc::channel::<SafetyMonitorEvent>(32);
        let monitor = match HumanSafetyMonitor::start(Arc::clone(&safety_flags), safety_tx) {
            Ok(m) => Some(m),
            Err(e) => {
                warn!("human safety hook thread unavailable: {e}");
                None
            }
        };

        let (audio_tx, audio_rx) = mpsc::channel::<AudioEvent>(64);
        let audio = Arc::new(AudioEngine::start(audio_tx, VadConfig::default()));

        let coordinator = Self {
            app,
            capture,
            a11y,
            injector,
            audio,
            safety_flags,
            safety_monitor: monitor,
            router: Arc::new(HybridCascadeRouter::new()),
            settings: Arc::new(RwLock::new(initial_settings)),
            state_machine: Arc::new(RwLock::new(SessionStateMachine::new(AgentMode::Act))),
            safety_engine: Arc::new(RwLock::new(SafetyEngine::new(SafetyConfig::default()))),
            approvals: Arc::new(RwLock::new(ApprovalManager::new())),
            // Invariant 2 & 4: bounded capacity <= 4, RAM-only, zeroized on eviction.
            frame_ring: Arc::new(Mutex::new(EphemeralFrameRing::new(4))),
            history: Arc::new(RwLock::new(Vec::with_capacity(32))),
            live_session: Arc::new(RwLock::new(None)),
            last_resumption_handle: Arc::new(RwLock::new(None)),
            cancelled_tool_ids: Arc::new(RwLock::new(HashSet::new())),
            last_interrupted_at_ms: Arc::new(AtomicU64::new(0)),
            last_server_output_at_ms: Arc::new(AtomicU64::new(0)),
            verifier: Arc::new(RwLock::new(ActionVerifier::default())),
            pending_recovery_feedback: Arc::new(RwLock::new(None)),
            pending_recovery_roi_jpeg: Arc::new(Mutex::new(None)),
            frames_captured: Arc::new(AtomicU64::new(0)),
            frames_dropped_static: Arc::new(AtomicU64::new(0)),
            last_latency_ms: Arc::new(AtomicU64::new(0)),
            capture_ms: Arc::new(AtomicU64::new(0)),
            a11y_ms: Arc::new(AtomicU64::new(0)),
            model_ttft_ms: Arc::new(AtomicU64::new(0)),
            action_ms: Arc::new(AtomicU64::new(0)),
            needs_onboarding: Arc::new(AtomicBool::new(!secrets::status().has_gemini_key)),
            capture_running: Arc::new(AtomicBool::new(true)),
            preview_generation: Arc::new(AtomicU64::new(0)),
            modality: Arc::new(RwLock::new(InputModality::Text)),
            status_message: Arc::new(RwLock::new("Ready".into())),
            active_window_title: Arc::new(RwLock::new(String::new())),
            mic_level_bits: Arc::new(AtomicU64::new(0)),
            user_caption: Arc::new(RwLock::new(String::new())),
            assistant_caption: Arc::new(RwLock::new(String::new())),
        };

        coordinator.spawn_safety_event_loop(safety_rx);
        coordinator.spawn_audio_actor(audio_rx);
        coordinator.spawn_capture_actor();
        coordinator
    }

    pub fn exclude_window_handle(&self, raw_hwnd: isize) {
        self.set_window_capture_excluded(raw_hwnd, true);
    }

    pub fn set_window_capture_excluded(&self, raw_hwnd: isize, excluded: bool) {
        if let Err(e) = self.capture.set_window_capture_excluded(raw_hwnd, excluded) {
            warn!("failed to set capture affinity (excluded={excluded}) on window {raw_hwnd}: {e}");
        }
    }

    pub async fn set_recording_mode(&self, enabled: bool) {
        self.settings.write().await.recording_mode = enabled;
        *self.status_message.write().await = if enabled {
            "Recording Mode ON (HUD visible to screen capture)".into()
        } else {
            "Recording Mode OFF (HUD excluded from capture)".into()
        };
        self.emit_current_snapshot().await;
    }

    pub async fn run_ui_preview(&self) -> Result<(), String> {
        if self.safety_flags.is_killed() {
            return Err("Kill switch active. Reset Pilot Zero before running preview.".into());
        }
        let my_gen = self.preview_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let prev_modality = *self.modality.read().await;
        let prev_mode = self.settings.read().await.mode;

        let app = self.app.clone();
        let flags = Arc::clone(&self.safety_flags);
        let preview_gen = Arc::clone(&self.preview_generation);
        let sm = Arc::clone(&self.state_machine);
        let modality = Arc::clone(&self.modality);
        let status = Arc::clone(&self.status_message);
        let user_caption = Arc::clone(&self.user_caption);
        let assistant_caption = Arc::clone(&self.assistant_caption);
        let mic_level_bits = Arc::clone(&self.mic_level_bits);
        let snap_ctx = self.snapshot_handles();

        tauri::async_runtime::spawn(async move {
            let is_cancelled = |flags: &SafetyFlags, preview_gen: &AtomicU64, gen: u64| {
                flags.is_killed() || preview_gen.load(Ordering::Acquire) != gen
            };

            // Stage 1 (0s - 4s): Guide Mode ring + arrow + tooltip + live user voice caption & mic bars.
            *modality.write().await = InputModality::Voice;
            *user_caption.write().await = String::new();
            *assistant_caption.write().await = String::new();
            *status.write().await = "UI Preview (1/3): Guide Mode & Live Voice".into();
            {
                let mut guard = sm.write().await;
                guard.set_mode(AgentMode::Guide);
                let _ = guard.apply(TransitionEvent::SubmitInstruction {
                    instruction: "Preview walkthrough".into(),
                    mode: AgentMode::Guide,
                });
            }

            let stage1_annotations = vec![
                OverlayAnnotation::Ring {
                    id: "preview-ring-1".into(),
                    center: pilotzero_core::NormalizedPoint::clamped(720, 260),
                    radius: 42,
                    color: "#38bdf8".into(),
                    label: Some("1. Export Report".into()),
                    pulse: true,
                },
                OverlayAnnotation::Arrow {
                    id: "preview-arrow-1".into(),
                    from: pilotzero_core::NormalizedPoint::clamped(540, 340),
                    to: pilotzero_core::NormalizedPoint::clamped(690, 282),
                    color: "#38bdf8".into(),
                    label: Some("Click here".into()),
                },
                OverlayAnnotation::Callout {
                    id: "preview-callout-1".into(),
                    anchor: pilotzero_core::NormalizedPoint::clamped(360, 340),
                    title: "Pilot Zero Guide Mode".into(),
                    body: "Zero-cursor visual guidance drawn on a click-through HUD.".into(),
                    color: "#38bdf8".into(),
                },
            ];
            emit_overlay(
                &app,
                &OverlayCommand::SetAnnotations {
                    annotations: stage1_annotations,
                },
            );
            emit_snapshot(&app, &snap_ctx).await;

            let user_line = "Show me how to export this report safely";
            let user_chars: Vec<char> = user_line.chars().collect();
            for tick in 0..40usize {
                if is_cancelled(&flags, &preview_gen, my_gen) {
                    break;
                }
                let shown = ((tick + 1) * user_chars.len() / 28).min(user_chars.len());
                *user_caption.write().await = user_chars[..shown].iter().collect();
                let level = 0.22 + 0.19 * ((tick as f64 * 0.65).sin().abs());
                mic_level_bits.store(level.to_bits(), Ordering::Relaxed);
                emit_snapshot(&app, &snap_ctx).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }

            // Stage 2 (4s - 7.5s): Highlight box + assistant caption.
            if !is_cancelled(&flags, &preview_gen, my_gen) {
                *status.write().await = "UI Preview (2/3): Target Highlight & Reply".into();
                let stage2_annotations = vec![
                    OverlayAnnotation::Rect {
                        id: "preview-rect-1".into(),
                        rect: NormalizedRect {
                            x: 645,
                            y: 225,
                            width: 150,
                            height: 68,
                        },
                        color: "#a78bfa".into(),
                        label: Some("Detected Export Button".into()),
                        fill_opacity: 0.18,
                    },
                    OverlayAnnotation::Ring {
                        id: "preview-ring-2".into(),
                        center: pilotzero_core::NormalizedPoint::clamped(720, 259),
                        radius: 48,
                        color: "#38bdf8".into(),
                        label: None,
                        pulse: true,
                    },
                    OverlayAnnotation::Callout {
                        id: "preview-callout-2".into(),
                        anchor: pilotzero_core::NormalizedPoint::clamped(320, 235),
                        title: "Hybrid A11y + Vision".into(),
                        body: "Native UIA fast-path ready — < 5 KB JSON IPC.".into(),
                        color: "#a78bfa".into(),
                    },
                ];
                emit_overlay(
                    &app,
                    &OverlayCommand::SetAnnotations {
                        annotations: stage2_annotations,
                    },
                );

                let assistant_line = "Found Export in the top-right toolbar. Checking safety policy…";
                let asst_chars: Vec<char> = assistant_line.chars().collect();
                for tick in 0..35usize {
                    if is_cancelled(&flags, &preview_gen, my_gen) {
                        break;
                    }
                    let shown = ((tick + 1) * asst_chars.len() / 24).min(asst_chars.len());
                    *assistant_caption.write().await = asst_chars[..shown].iter().collect();
                    let level = 0.16 + 0.14 * ((tick as f64 * 0.55).cos().abs());
                    mic_level_bits.store(level.to_bits(), Ordering::Relaxed);
                    emit_snapshot(&app, &snap_ctx).await;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }

            // Stage 3 (7.5s - 12s): Tier-2 Amber Safety Gate preview banner (zero real OS action).
            if !is_cancelled(&flags, &preview_gen, my_gen) {
                mic_level_bits.store(0.0f64.to_bits(), Ordering::Relaxed);
                *status.write().await = "UI Preview (3/3): Tier-2 Safety Gate (Esc × 2 exits)".into();
                let banner = ApprovalBanner {
                    approval_id: format!("preview-{my_gen}"),
                    tier: pilotzero_core::SafetyTier::High,
                    category: "destructive_command".into(),
                    reason: "PREVIEW: High-risk action paused for human approval".into(),
                    action_summary: "Sample only — no real action will execute".into(),
                    target_rect: Some(NormalizedRect {
                        x: 410,
                        y: 520,
                        width: 180,
                        height: 54,
                    }),
                    expires_at_ms: now_unix_ms() + 10_000,
                };
                emit_overlay(
                    &app,
                    &OverlayCommand::SetAnnotations {
                        annotations: vec![OverlayAnnotation::Rect {
                            id: "preview-safety-rect".into(),
                            rect: NormalizedRect {
                                x: 410,
                                y: 520,
                                width: 180,
                                height: 54,
                            },
                            color: "#fbbf24".into(),
                            label: Some("Safety Gate".into()),
                            fill_opacity: 0.2,
                        }],
                    },
                );
                emit_overlay(&app, &OverlayCommand::ShowApproval { banner: banner.clone() });
                let _ = sm.write().await.apply(TransitionEvent::RequestApproval {
                    approval_id: banner.approval_id,
                    tier: banner.tier,
                    category: banner.category,
                    reason: banner.reason,
                    action_summary: banner.action_summary,
                    target_rect: banner.target_rect,
                    expires_at_ms: banner.expires_at_ms,
                });
                flags.set_awaiting_approval(true);
                emit_snapshot(&app, &snap_ctx).await;

                for _ in 0..45usize {
                    if is_cancelled(&flags, &preview_gen, my_gen) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }

            // Clean reset when finished (or superseded cleanly without overwriting newer state).
            if preview_gen.load(Ordering::Acquire) == my_gen {
                flags.set_awaiting_approval(false);
                mic_level_bits.store(0.0f64.to_bits(), Ordering::Relaxed);
                *user_caption.write().await = String::new();
                *assistant_caption.write().await = String::new();
                *modality.write().await = prev_modality;
                if !flags.is_killed() {
                    let mut guard = sm.write().await;
                    guard.set_mode(prev_mode);
                    let _ = guard.apply(TransitionEvent::RejectApproval);
                    let _ = guard.apply(TransitionEvent::Complete);
                    *status.write().await = "UI Preview complete".into();
                }
                emit_overlay(&app, &OverlayCommand::ClearAll);
                emit_snapshot(&app, &snap_ctx).await;
            }
        });

        Ok(())
    }

    fn spawn_safety_event_loop(&self, mut rx: mpsc::Receiver<SafetyMonitorEvent>) {
        let app = self.app.clone();
        let sm = Arc::clone(&self.state_machine);
        let approvals = Arc::clone(&self.approvals);
        let flags = Arc::clone(&self.safety_flags);
        let injector = Arc::clone(&self.injector);
        let a11y = Arc::clone(&self.a11y);
        let capture = Arc::clone(&self.capture);
        let live = Arc::clone(&self.live_session);
        let audio = Arc::clone(&self.audio);
        let status = Arc::clone(&self.status_message);
        let frame_ring = Arc::clone(&self.frame_ring);
        let preview_gen = Arc::clone(&self.preview_generation);
        let snapshot_ctx = self.snapshot_handles();

        tauri::async_runtime::spawn(async move {
            while let Some(ev) = rx.recv().await {
                match ev {
                    SafetyMonitorEvent::KillSwitch { at_ms } => {
                        preview_gen.fetch_add(1, Ordering::AcqRel);
                        snapshot_ctx.mic_level_bits.store(0.0f64.to_bits(), Ordering::Relaxed);
                        *snapshot_ctx.user_caption.write().await = String::new();
                        *snapshot_ctx.assistant_caption.write().await = String::new();
                        flags.trigger_kill();
                        audio.flush_playback();
                        approvals.write().await.clear_all();
                        frame_ring.lock().wipe();
                        if let Some(client) = live.write().await.take() {
                            client.close().await;
                        }
                        let _ = sm.write().await.apply(TransitionEvent::Kill { at_ms });
                        *status.write().await = "Killed (Esc × 2) — click Reset to resume".into();
                        emit_overlay(&app, &OverlayCommand::ClearAll);
                        emit_snapshot(&app, &snapshot_ctx).await;
                        warn!("HARD KILL SWITCH activated at {at_ms}");
                    }
                    SafetyMonitorEvent::HumanPreempt { reason, at_ms } => {
                        flags.set_agent_active(false);
                        let _ = sm
                            .write()
                            .await
                            .apply(TransitionEvent::HumanPreempt { reason: reason.clone(), at_ms });
                        *status.write().await = format!("Paused: {reason}");
                        emit_overlay(&app, &OverlayCommand::ClearApproval);
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    SafetyMonitorEvent::ApprovalCancelKey { .. } => {
                        preview_gen.fetch_add(1, Ordering::AcqRel);
                        snapshot_ctx.mic_level_bits.store(0.0f64.to_bits(), Ordering::Relaxed);
                        *snapshot_ctx.user_caption.write().await = String::new();
                        *snapshot_ctx.assistant_caption.write().await = String::new();
                        flags.set_awaiting_approval(false);
                        approvals.write().await.clear_all();
                        let _ = sm.write().await.apply(TransitionEvent::RejectApproval);
                        *status.write().await = "Action cancelled by user (Esc)".into();
                        emit_overlay(&app, &OverlayCommand::ClearAll);
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    SafetyMonitorEvent::ApprovalConfirmKey { .. } => {
                        let approval_id = {
                            let guard = sm.read().await;
                            match guard.state() {
                                AgentState::AwaitingApproval { approval_id, .. } => {
                                    Some(approval_id.clone())
                                }
                                _ => None,
                            }
                        };
                        if let Some(id) = approval_id {
                            flags.set_awaiting_approval(false);
                            let consumed = approvals.write().await.consume(&id);
                            match consumed {
                                Ok(action) => {
                                    let _ = sm.write().await.apply(TransitionEvent::Approve {
                                        approval_id: id,
                                        step: 1,
                                        summary: "Approved by human".into(),
                                    });
                                    emit_overlay(&app, &OverlayCommand::ClearApproval);
                                    if let Ok(mapper) = capture.build_coordinate_mapper() {
                                        flags.set_agent_active(true);
                                        let _ = execute_single_action(
                                            &action, &mapper, &injector, &a11y, &flags, &app,
                                        )
                                        .await;
                                        flags.set_agent_active(false);
                                    }
                                    let _ = sm.write().await.apply(TransitionEvent::Complete);
                                    *status.write().await = "Approved action executed".into();
                                }
                                Err(e) => {
                                    let _ = sm.write().await.apply(TransitionEvent::RejectApproval);
                                    *status.write().await = format!("Approval error: {e}");
                                }
                            }
                            emit_snapshot(&app, &snapshot_ctx).await;
                        }
                    }
                }
            }
        });
    }

    /// Pure-Rust audio actor bridging WASAPI 16kHz PCM/VAD events into Gemini Live
    /// (with `audioStreamEnd` + 4s post-interruption watchdog) or local Whisper offline STT.
    /// Raw audio NEVER crosses Tauri WebView IPC; UI receives only throttled <= 20Hz MicLevel floats.
    fn spawn_audio_actor(&self, mut audio_rx: mpsc::Receiver<AudioEvent>) {
        let app = self.app.clone();
        let audio = Arc::clone(&self.audio);
        let live = Arc::clone(&self.live_session);
        let settings = Arc::clone(&self.settings);
        let modality = Arc::clone(&self.modality);
        let mic_bits = Arc::clone(&self.mic_level_bits);
        let status = Arc::clone(&self.status_message);
        let user_caption = Arc::clone(&self.user_caption);
        let last_interrupted = Arc::clone(&self.last_interrupted_at_ms);
        let last_server_out = Arc::clone(&self.last_server_output_at_ms);
        let sm = Arc::clone(&self.state_machine);
        let snapshot_ctx = self.snapshot_handles();

        tauri::async_runtime::spawn(async move {
            let mut last_ui_level_emit = Instant::now();
            let mut offline_utterance: Vec<u8> = Vec::with_capacity(16_000 * 2 * 4);

            while let Some(ev) = audio_rx.recv().await {
                match ev {
                    AudioEvent::MicLevel(level) => {
                        mic_bits.store((level as f64).to_bits(), Ordering::Relaxed);
                        // Throttle UI level updates strictly <= 20Hz (50ms min interval).
                        if last_ui_level_emit.elapsed() >= Duration::from_millis(50) {
                            last_ui_level_emit = Instant::now();
                            emit_snapshot(&app, &snapshot_ctx).await;
                        }
                    }
                    AudioEvent::BargeInTriggered => {
                        audio.flush_playback();
                        last_interrupted.store(now_unix_ms(), Ordering::Release);
                        let _ = sm.write().await.apply(TransitionEvent::StartListening);
                        *status.write().await = "Listening (barge-in)".into();
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    AudioEvent::SpeechStart => {
                        offline_utterance.clear();
                        let _ = sm.write().await.apply(TransitionEvent::StartListening);
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    AudioEvent::Pcm16Chunk(chunk) => {
                        if *modality.read().await != InputModality::Voice {
                            continue;
                        }
                        let provider = settings.read().await.active_provider;
                        if provider == ProviderKind::GeminiLive {
                            if let Some(client) = live.read().await.as_ref() {
                                client.try_send_pcm16_audio(chunk);
                            }
                        } else if offline_utterance.len() < 16_000 * 2 * 20 {
                            offline_utterance.extend_from_slice(&chunk);
                        }
                    }
                    AudioEvent::SpeechEnd => {
                        if *modality.read().await != InputModality::Voice {
                            continue;
                        }
                        let provider = settings.read().await.active_provider;
                        if provider == ProviderKind::GeminiLive {
                            if let Some(client) = live.read().await.as_ref() {
                                let _ = client.send_audio_stream_end().await;
                            }
                            // 4-second post-interruption watchdog prevents hanging in silence.
                            let interrupted_at = last_interrupted.load(Ordering::Acquire);
                            if interrupted_at > 0 {
                                let live_wd = Arc::clone(&live);
                                let out_wd = Arc::clone(&last_server_out);
                                let int_wd = Arc::clone(&last_interrupted);
                                tauri::async_runtime::spawn(async move {
                                    tokio::time::sleep(Duration::from_secs(4)).await;
                                    if int_wd.load(Ordering::Acquire) == interrupted_at
                                        && out_wd.load(Ordering::Acquire) < interrupted_at
                                    {
                                        int_wd.store(0, Ordering::Release);
                                        if let Some(client) = live_wd.read().await.as_ref() {
                                            let _ = client
                                                .send_text_turn(
                                                    "Please briefly respond to my latest request."
                                                        .into(),
                                                )
                                                .await;
                                        }
                                    }
                                });
                            }
                        } else if !offline_utterance.is_empty() {
                            let pcm = std::mem::take(&mut offline_utterance);
                            let whisper_url = settings.read().await.whisper_endpoint_url.clone();
                            let cap_target = Arc::clone(&user_caption);
                            let st_target = Arc::clone(&status);
                            let app_t = app.clone();
                            let snap_t = SnapshotHandles {
                                sm: Arc::clone(&snapshot_ctx.sm),
                                settings: Arc::clone(&snapshot_ctx.settings),
                                modality: Arc::clone(&snapshot_ctx.modality),
                                router: Arc::clone(&snapshot_ctx.router),
                                audio: Arc::clone(&snapshot_ctx.audio),
                                last_latency_ms: Arc::clone(&snapshot_ctx.last_latency_ms),
                                capture_ms: Arc::clone(&snapshot_ctx.capture_ms),
                                a11y_ms: Arc::clone(&snapshot_ctx.a11y_ms),
                                model_ttft_ms: Arc::clone(&snapshot_ctx.model_ttft_ms),
                                action_ms: Arc::clone(&snapshot_ctx.action_ms),
                                verifier: Arc::clone(&snapshot_ctx.verifier),
                                needs_onboarding: Arc::clone(&snapshot_ctx.needs_onboarding),
                                frames_captured: Arc::clone(&snapshot_ctx.frames_captured),
                                frames_dropped_static: Arc::clone(
                                    &snapshot_ctx.frames_dropped_static,
                                ),
                                status_message: Arc::clone(&snapshot_ctx.status_message),
                                active_window_title: Arc::clone(&snapshot_ctx.active_window_title),
                                mic_level_bits: Arc::clone(&snapshot_ctx.mic_level_bits),
                                user_caption: Arc::clone(&snapshot_ctx.user_caption),
                                assistant_caption: Arc::clone(&snapshot_ctx.assistant_caption),
                            };
                            tauri::async_runtime::spawn(async move {
                                if let Ok(bridge) = LocalAudioBridge::new(whisper_url) {
                                    if let Ok(text) = bridge.transcribe_pcm16_16k(&pcm).await {
                                        if !text.is_empty() {
                                            *cap_target.write().await = text.clone();
                                            *st_target.write().await = format!("Heard: {text}");
                                            emit_snapshot(&app_t, &snap_t).await;
                                        }
                                    }
                                }
                            });
                        }
                    }
                }
            }
        });
    }

    fn spawn_capture_actor(&self) {
        let capture = Arc::clone(&self.capture);
        let settings = Arc::clone(&self.settings);
        let frame_ring = Arc::clone(&self.frame_ring);
        let live = Arc::clone(&self.live_session);
        let running = Arc::clone(&self.capture_running);
        let captured_ctr = Arc::clone(&self.frames_captured);
        let dropped_ctr = Arc::clone(&self.frames_dropped_static);
        let state_machine = Arc::clone(&self.state_machine);

        // Bounded capacity-4 ring channel (Invariant 2).
        let (pkt_tx, mut pkt_rx) = mpsc::channel::<CapturePacket>(4);

        // Consumer forwards deltas to RAM ring + active Gemini Live session.
        let live_consumer = Arc::clone(&live);
        tauri::async_runtime::spawn(async move {
            while let Some(pkt) = pkt_rx.recv().await {
                if let Some(client) = live_consumer.read().await.as_ref() {
                    client.try_send_jpeg_frame(pkt.jpeg_bytes.clone());
                }
                frame_ring.lock().push_frame(pkt.jpeg_bytes);
            }
        });

        // Producer runs blocking native capture on Tokio's blocking pool so async tasks never stall.
        tauri::async_runtime::spawn(async move {
            let mut differ = DHashDiffer::new(SpeedPreset::Balanced.dhash_threshold());
            while running.load(Ordering::Relaxed) {
                let (interval_ms, threshold, quality) = {
                    let s = settings.read().await;
                    (
                        s.speed_preset.capture_interval_ms(),
                        s.speed_preset.dhash_threshold(),
                        s.speed_preset.jpeg_quality(),
                    )
                };
                differ.set_threshold(threshold);

                let should_capture = {
                    let sm = state_machine.read().await;
                    sm.state().is_active() || live.read().await.is_some()
                };

                if should_capture {
                    let cap_clone = Arc::clone(&capture);
                    let res = tokio::task::spawn_blocking(move || {
                        cap_clone.capture_primary_if_changed(16)
                    })
                    .await;
                    if let Ok(Ok(CaptureOutcome::Frame(mut raw))) = res {
                        captured_ctr.fetch_add(1, Ordering::Relaxed);
                        let diff = differ.evaluate(&raw);
                        if diff.changed {
                            let enc = tokio::task::spawn_blocking(move || {
                                let out = encode_frame_jpeg(
                                    &raw,
                                    EncodeOptions {
                                        max_width: LIVE_MAX_WIDTH,
                                        max_height: LIVE_MAX_HEIGHT,
                                        quality,
                                    },
                                );
                                // Immediately zeroize raw BGRA/RGBA pixels (Invariant 4).
                                raw.wipe();
                                out
                            })
                            .await;
                            if let Ok(Ok(encoded)) = enc {
                                // Drop-oldest non-blocking send so latency never accumulates.
                                let _ = pkt_tx.try_send(CapturePacket {
                                    jpeg_bytes: encoded.jpeg_bytes,
                                    captured_at_ms: encoded.captured_at_ms,
                                });
                            }
                        } else {
                            dropped_ctr.fetch_add(1, Ordering::Relaxed);
                            raw.wipe();
                        }
                    }
                }

                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
            }
        });
    }

    pub async fn get_snapshot(&self) -> UiStateSnapshot {
        build_snapshot(&self.snapshot_handles()).await
    }

    pub async fn get_settings(&self) -> AgentSettings {
        self.settings.read().await.clone()
    }

    pub async fn update_settings(&self, new_settings: AgentSettings) -> Result<(), String> {
        self.safety_flags
            .set_preemption_distance_px(new_settings.human_preemption_distance_px);
        self.safety_flags
            .set_double_esc_window_ms(new_settings.kill_switch_double_esc_ms);
        self.safety_engine
            .write()
            .await
            .set_enabled(new_settings.enable_safety_gate);
        self.state_machine.write().await.set_mode(new_settings.mode);
        *self.settings.write().await = new_settings;
        self.emit_current_snapshot().await;
        Ok(())
    }

    pub async fn set_mode(&self, mode: AgentMode) {
        self.settings.write().await.mode = mode;
        self.state_machine.write().await.set_mode(mode);
        emit_overlay(&self.app, &OverlayCommand::ClearAll);
        *self.status_message.write().await = match mode {
            AgentMode::Act => "Act Mode ready".into(),
            AgentMode::Guide => "Guide Mode ready (cursor untouched)".into(),
        };
        self.emit_current_snapshot().await;
    }

    pub async fn set_modality(&self, modality: InputModality) -> Result<(), String> {
        *self.modality.write().await = modality;
        if modality == InputModality::Voice {
            self.start_live_session_if_gemini().await?;
        }
        self.emit_current_snapshot().await;
        Ok(())
    }

    pub async fn set_provider(&self, provider: ProviderKind) {
        self.settings.write().await.active_provider = provider;
        if provider != ProviderKind::GeminiLive {
            if let Some(client) = self.live_session.write().await.take() {
                client.close().await;
            }
        }
        self.emit_current_snapshot().await;
    }

    pub fn is_mic_muted(&self) -> bool {
        self.audio.is_muted()
    }

    pub async fn active_mode(&self) -> AgentMode {
        self.settings.read().await.mode
    }

    pub async fn refresh_onboarding_status(&self) {
        let has_gemini = secrets::status().has_gemini_key;
        if has_gemini {
            self.needs_onboarding.store(false, Ordering::Release);
            return;
        }
        let discovered = probe_local_endpoints().await;
        let has_local_vision = discovered.iter().any(|m| m.is_vision_capable);
        self.needs_onboarding
            .store(!has_local_vision, Ordering::Release);
    }

    pub async fn pull_ollama_model_stream(&self, model_tag: String) -> Result<(), String> {
        let app = self.app.clone();
        pull_ollama_model(&model_tag, move |progress: OllamaPullProgress| {
            let _ = app.emit(EVENT_OLLAMA_PULL, progress);
        })
        .await
        .map_err(|e| e.to_string())?;
        self.refresh_onboarding_status().await;
        self.emit_current_snapshot().await;
        Ok(())
    }

    pub fn set_mic_muted(&self, muted: bool) {
        self.audio.set_muted(muted);
    }

    pub fn push_mic_pcm16(&self, pcm16: Vec<u8>) {
        let rms = pilotzero_llm::LocalAudioBridge::pcm16_rms_energy(&pcm16);
        self.mic_level_bits
            .store((rms as f64).to_bits(), Ordering::Relaxed);
        if let Ok(guard) = self.live_session.try_read() {
            if let Some(client) = guard.as_ref() {
                client.try_send_pcm16_audio(pcm16);
            }
        }
    }

    pub async fn submit_instruction(&self, instruction: String) -> Result<(), String> {
        let trimmed = instruction.trim().to_string();
        if trimmed.is_empty() {
            return Ok(());
        }
        if self.safety_flags.is_killed() {
            return Err("Kill switch active. Reset Pilot Zero before running new actions.".into());
        }
        self.preview_generation.fetch_add(1, Ordering::AcqRel);
        self.safety_flags.resume_from_human_pause();

        let settings = self.settings.read().await.clone();
        self.state_machine
            .write()
            .await
            .apply(TransitionEvent::SubmitInstruction {
                instruction: trimmed.clone(),
                mode: settings.mode,
            })
            .map_err(|e| e.to_string())?;
        *self.status_message.write().await = format!("Planning: {trimmed}");
        self.emit_current_snapshot().await;

        // If Gemini Live is active and selected, send text turn directly over WebSocket.
        if settings.active_provider == ProviderKind::GeminiLive {
            self.start_live_session_if_gemini().await?;
            if let Some(client) = self.live_session.read().await.as_ref() {
                client
                    .send_text_turn(trimmed)
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(());
            }
        }

        // Capture fresh frame + A11y tree for Hybrid Cascade Router.
        let mapper = self
            .capture
            .build_coordinate_mapper()
            .map_err(|e| e.to_string())?;
        let mapper_a11y = mapper.clone();
        let a11y_clone = Arc::clone(&self.a11y);
        let a11y_started = Instant::now();
        let a11y_tree = tokio::task::spawn_blocking(move || {
            a11y_clone
                .extract_foreground_tree(&mapper_a11y, ExtractOptions::default())
                .unwrap_or_else(|_| A11yTree::empty("Desktop", ""))
        })
        .await
        .unwrap_or_else(|_| A11yTree::empty("Desktop", ""));
        self.a11y_ms
            .store(a11y_started.elapsed().as_millis() as u64, Ordering::Relaxed);

        *self.active_window_title.write().await = a11y_tree.window_title.clone();

        // Attach zoomed high-res ROI crop & structured no_op_feedback when recovering from StuckNoOp.
        let recovery_roi = self.pending_recovery_roi_jpeg.lock().take();
        let recovery_note = self.pending_recovery_feedback.write().await.take();
        let cached_frame = self.frame_ring.lock().latest().map(|s| s.to_vec());
        let cap_started = Instant::now();
        let frame_jpeg = match recovery_roi.or(cached_frame) {
            Some(buf) => Some(buf),
            None => {
                let cap_clone = Arc::clone(&self.capture);
                let quality = settings.speed_preset.jpeg_quality();
                tokio::task::spawn_blocking(move || {
                    let mut raw = cap_clone.capture_primary().ok()?;
                    let enc = encode_frame_jpeg(
                        &raw,
                        EncodeOptions {
                            max_width: LIVE_MAX_WIDTH,
                            max_height: LIVE_MAX_HEIGHT,
                            quality,
                        },
                    )
                    .ok()?;
                    raw.wipe();
                    Some(enc.jpeg_bytes)
                })
                .await
                .ok()
                .flatten()
            }
        };
        self.capture_ms
            .store(cap_started.elapsed().as_millis() as u64, Ordering::Relaxed);

        let provider = self.build_provider(&settings)?;
        let mut history_summary = self.history.read().await.clone();
        let effective_instruction = match recovery_note {
            Some(note) => {
                history_summary.push(note.clone());
                format!("{trimmed}\n[{note}]")
            }
            None => trimmed,
        };
        let req = AgentRequest {
            instruction: effective_instruction,
            mode: settings.mode,
            a11y_tree: a11y_tree.clone(),
            frame_jpeg,
            history_summary,
            custom_instructions: settings.custom_instructions.clone(),
        };

        let model_started = Instant::now();
        let decision = match self
            .router
            .route(&req, settings.enable_a11y_fast_path, provider)
            .await
        {
            Ok(d) => d,
            Err(e) => {
                let msg = e.to_string();
                let _ = self.state_machine.write().await.apply(TransitionEvent::Fail {
                    code: "provider_error".into(),
                    message: msg.clone(),
                });
                *self.status_message.write().await = msg.clone();
                self.emit_current_snapshot().await;
                return Err(msg);
            }
        };
        self.model_ttft_ms
            .store(model_started.elapsed().as_millis() as u64, Ordering::Relaxed);

        self.last_latency_ms
            .store(decision.latency_us / 1000, Ordering::Relaxed);
        *self.status_message.write().await = if decision.reasoning.is_empty() {
            format!("Executed via {}", decision.model)
        } else {
            decision.reasoning.clone()
        };

        self.execute_action_batch(
            decision.actions,
            &a11y_tree,
            &mapper,
            settings.mode,
            settings.speed_preset.action_settle_ms(),
        )
        .await;

        Ok(())
    }

    async fn execute_action_batch(
        &self,
        actions: Vec<ActionCommand>,
        a11y_tree: &A11yTree,
        mapper: &CoordinateMapper,
        mode: AgentMode,
        settle_ms: u64,
    ) {
        let mut annotations = Vec::new();

        for (idx, action) in actions.into_iter().enumerate() {
            if self.safety_flags.is_killed() || self.safety_flags.is_paused_by_human() {
                break;
            }

            // Tier-1 deterministic safety evaluation BEFORE every mutating action.
            let target_node = match &action {
                ActionCommand::InvokeA11y { node_id, .. }
                | ActionCommand::SetValueA11y { node_id, .. } => a11y_tree.find_by_id(*node_id),
                ActionCommand::Click { point, .. }
                | ActionCommand::DoubleClick { point, .. }
                | ActionCommand::RightClick { point, .. } => {
                    let index = pilotzero_a11y::A11yIndex::new(a11y_tree);
                    index.node_at_point(point.x, point.y)
                }
                _ => None,
            };
            let focused_node = pilotzero_a11y::A11yIndex::new(a11y_tree).focused_node();
            let ctx = ActionContext {
                window_title: &a11y_tree.window_title,
                process_name: &a11y_tree.process_name,
                target_node,
                focused_node,
            };

            let verdict = self.safety_engine.read().await.evaluate(&action, &ctx);
            match verdict {
                SafetyVerdict::Allow => {}
                SafetyVerdict::Deny { reason } => {
                    *self.status_message.write().await = format!("Blocked by safety: {reason}");
                    let _ = self.state_machine.write().await.apply(TransitionEvent::Complete);
                    self.emit_current_snapshot().await;
                    return;
                }
                SafetyVerdict::RequireApproval {
                    tier,
                    category,
                    reason,
                    target_rect,
                    target_label,
                    ..
                } => {
                    let ttl = self.safety_engine.read().await.approval_ttl_ms();
                    let ticket = self.approvals.write().await.issue(action, ttl);
                    self.safety_flags.set_agent_active(false);
                    self.safety_flags.set_awaiting_approval(true);
                    let _ = self
                        .state_machine
                        .write()
                        .await
                        .apply(TransitionEvent::RequestApproval {
                            approval_id: ticket.approval_id.clone(),
                            tier,
                            category: category.label().into(),
                            reason: reason.clone(),
                            action_summary: target_label.clone(),
                            target_rect,
                            expires_at_ms: ticket.expires_at_ms,
                        });
                    emit_overlay(
                        &self.app,
                        &OverlayCommand::ShowApproval {
                            banner: ApprovalBanner {
                                approval_id: ticket.approval_id,
                                tier,
                                category: category.label().into(),
                                reason,
                                action_summary: target_label,
                                target_rect,
                                expires_at_ms: ticket.expires_at_ms,
                            },
                        },
                    );
                    *self.status_message.write().await =
                        "Safety Gate: Press Enter to approve or Esc to cancel".into();
                    self.emit_current_snapshot().await;
                    return;
                }
            }

            if mode == AgentMode::Guide {
                if let Some(ann) = action_to_annotation(&action) {
                    annotations.push(ann);
                }
                let _ = self.state_machine.write().await.apply(TransitionEvent::BeginGuide {
                    summary: "Showing visual guide".into(),
                });
                continue;
            }

            // Act Mode closed-loop execution + ActionVerifier.
            let is_verifiable = matches!(
                action,
                ActionCommand::Click { .. }
                    | ActionCommand::DoubleClick { .. }
                    | ActionCommand::RightClick { .. }
                    | ActionCommand::TypeText { .. }
                    | ActionCommand::PressHotkey { .. }
                    | ActionCommand::InvokeA11y { .. }
                    | ActionCommand::SetValueA11y { .. }
            );
            let target_pt = action_target_point(&action);
            let before_obs = if is_verifiable {
                Some(self.observe_ui_state(mapper).await)
            } else {
                None
            };
            self.verifier.write().await.record_target(target_pt);

            let _ = self.state_machine.write().await.apply(TransitionEvent::BeginAction {
                step: (idx + 1) as u32,
                summary: format!("Step {}", idx + 1),
                command: action.clone(),
            });
            let act_started = Instant::now();
            self.safety_flags.set_agent_active(true);
            let res = execute_single_action(
                &action,
                mapper,
                &self.injector,
                &self.a11y,
                &self.safety_flags,
                &self.app,
            )
            .await;
            self.safety_flags.set_agent_active(false);
            self.action_ms
                .store(act_started.elapsed().as_millis() as u64, Ordering::Relaxed);

            match res {
                Ok(desc) => {
                    let mut h = self.history.write().await;
                    h.push(desc);
                    if h.len() > 24 {
                        h.remove(0);
                    }
                }
                Err(e) => {
                    warn!("action execution stopped: {e}");
                    *self.status_message.write().await = e;
                    break;
                }
            }

            // Adaptive 250ms settle window (aborts immediately on kill/preemption).
            if let Some(before) = before_obs {
                let settle_total = settle_ms.clamp(250, 350);
                let mut waited = 0u64;
                while waited < settle_total {
                    if self.safety_flags.is_killed() || self.safety_flags.is_paused_by_human() {
                        break;
                    }
                    let slice = (settle_total - waited).min(25);
                    tokio::time::sleep(Duration::from_millis(slice)).await;
                    waited += slice;
                }
                if !self.safety_flags.is_killed() && !self.safety_flags.is_paused_by_human() {
                    let after = self.observe_ui_state(mapper).await;
                    let outcome = self.verifier.write().await.evaluate(&before, &after);
                    match outcome {
                        VerificationOutcome::Progressed { .. } | VerificationOutcome::NoOp { .. } => {}
                        VerificationOutcome::StuckNoOp {
                            roi_center,
                            feedback,
                            ..
                        } => {
                            let roi = roi_center.map(|(cx, cy)| NormalizedRect {
                                x: cx.saturating_sub(140),
                                y: cy.saturating_sub(110),
                                width: 280.min(1000 - cx.saturating_sub(140)),
                                height: 220.min(1000 - cy.saturating_sub(110)),
                            });
                            if let Some(roi_rect) = roi {
                                let cap = Arc::clone(&self.capture);
                                if let Ok(Ok(mut raw)) = tokio::task::spawn_blocking(move || {
                                    cap.capture_roi_highres(0, roi_rect)
                                })
                                .await
                                {
                                    if let Ok(enc) = encode_frame_jpeg(
                                        &raw,
                                        EncodeOptions::with_max_edge(640, 82),
                                    ) {
                                        *self.pending_recovery_roi_jpeg.lock() =
                                            Some(enc.jpeg_bytes);
                                    }
                                    raw.wipe();
                                }
                            }
                            *self.pending_recovery_feedback.write().await = Some(feedback);
                            *self.status_message.write().await =
                                "No-op detected; capturing high-res ROI for recovery".into();
                        }
                        VerificationOutcome::CircuitBreakerTripped { reason, .. } => {
                            self.safety_flags.pause_for_human(now_unix_ms());
                            let _ = self.state_machine.write().await.apply(
                                TransitionEvent::HumanPreempt {
                                    reason: reason.clone(),
                                    at_ms: now_unix_ms(),
                                },
                            );
                            *self.status_message.write().await = reason;
                            self.emit_current_snapshot().await;
                            return;
                        }
                    }
                }
            } else if settle_ms > 0 {
                tokio::time::sleep(Duration::from_millis(settle_ms)).await;
            }
        }

        if !annotations.is_empty() {
            emit_overlay(&self.app, &OverlayCommand::SetAnnotations { annotations });
        }

        let _ = self.state_machine.write().await.apply(TransitionEvent::Complete);
        // Lazy resource hygiene: disconnect live WebSocket when returning to Idle.
        if let Some(client) = self.live_session.write().await.take() {
            client.close().await;
        }
        self.emit_current_snapshot().await;
    }

    pub async fn approve_action(&self, approval_id: String) -> Result<(), String> {
        self.safety_flags.set_awaiting_approval(false);
        let action = self
            .approvals
            .write()
            .await
            .consume(&approval_id)
            .map_err(|e| e.to_string())?;
        self.state_machine
            .write()
            .await
            .apply(TransitionEvent::Approve {
                approval_id,
                step: 1,
                summary: "Approved by user".into(),
            })
            .map_err(|e| e.to_string())?;
        emit_overlay(&self.app, &OverlayCommand::ClearApproval);

        let mapper = self
            .capture
            .build_coordinate_mapper()
            .map_err(|e| e.to_string())?;
        self.safety_flags.set_agent_active(true);
        let res = execute_single_action(
            &action,
            &mapper,
            &self.injector,
            &self.a11y,
            &self.safety_flags,
            &self.app,
        )
        .await;
        self.safety_flags.set_agent_active(false);
        let _ = self.state_machine.write().await.apply(TransitionEvent::Complete);
        // Lazy resource hygiene: disconnect live WebSocket when returning to Idle.
        if let Some(client) = self.live_session.write().await.take() {
            client.close().await;
        }
        self.emit_current_snapshot().await;
        res.map(|_| ())
    }

    pub async fn reject_action(&self, approval_id: String) {
        self.safety_flags.set_awaiting_approval(false);
        self.approvals.write().await.cancel(&approval_id);
        let _ = self
            .state_machine
            .write()
            .await
            .apply(TransitionEvent::RejectApproval);
        emit_overlay(&self.app, &OverlayCommand::ClearAll);
        *self.status_message.write().await = "Action rejected".into();
        self.emit_current_snapshot().await;
    }

    pub async fn resume_session(&self) {
        self.safety_flags.resume_from_human_pause();
        let _ = self.state_machine.write().await.apply(TransitionEvent::Resume);
        *self.status_message.write().await = "Ready".into();
        self.emit_current_snapshot().await;
    }

    pub async fn trigger_kill_switch(&self) {
        self.safety_flags.trigger_kill();
        self.audio.flush_playback();
        self.approvals.write().await.clear_all();
        self.frame_ring.lock().wipe();
        if let Some(client) = self.live_session.write().await.take() {
            client.close().await;
        }
        let _ = self
            .state_machine
            .write()
            .await
            .apply(TransitionEvent::Kill { at_ms: now_unix_ms() });
        emit_overlay(&self.app, &OverlayCommand::ClearAll);
        *self.status_message.write().await = "Killed — click Reset to restart".into();
        self.emit_current_snapshot().await;
    }

    pub async fn reset_session(&self) {
        self.safety_flags.reset_all();
        self.approvals.write().await.clear_all();
        self.frame_ring.lock().wipe();
        self.history.write().await.clear();
        if let Some(client) = self.live_session.write().await.take() {
            client.close().await;
        }
        *self.last_resumption_handle.write().await = None;
        let _ = self.state_machine.write().await.apply(TransitionEvent::Reset);
        emit_overlay(&self.app, &OverlayCommand::ClearAll);
        *self.status_message.write().await = "Ready".into();
        self.emit_current_snapshot().await;
    }

    pub async fn discover_local_models(&self) -> Vec<DiscoveredLocalModel> {
        probe_local_endpoints().await
    }

    /// Runs automated startup diagnostics for `--self-test`.
    pub async fn run_self_test(&self, windows: Vec<String>) -> serde_json::Value {
        let dpi_v2 = is_per_monitor_v2_dpi();
        let keyring_res = secrets::self_test_roundtrip();
        let keyring_ok = keyring_res.is_ok();
        let keyring_detail = match keyring_res {
            Ok(()) => "read/write/delete ok".to_string(),
            Err(e) => e.to_string(),
        };

        // UIA MTA thread responsiveness check.
        let uia_ok = match self.capture.build_coordinate_mapper() {
            Ok(mapper) => {
                let a11y_clone = Arc::clone(&self.a11y);
                matches!(
                    tokio::task::spawn_blocking(move || {
                        a11y_clone.extract_foreground_tree(&mapper, ExtractOptions::default())
                    })
                    .await,
                    Ok(Ok(_)) | Ok(Err(pilotzero_a11y::A11yError::NoForegroundWindow))
                )
            }
            Err(_) => false,
        };

        // Lock-free kill-switch hook thread & Esc x 2 atomic flag reset verification.
        let hook_thread_id = self
            .safety_monitor
            .as_ref()
            .map(HumanSafetyMonitor::thread_id)
            .unwrap_or(0);
        let test_flags = SafetyFlags::new(15, 1000);
        let first_esc = test_flags.record_physical_escape(1000);
        let second_esc = test_flags.record_physical_escape(1400);
        let killed = test_flags.is_killed();
        test_flags.reset_all();
        let reset_ok = !test_flags.is_killed();
        let kill_switch_ok = !first_esc && second_esc && killed && reset_ok;

        let windows_ok = windows.len() == 3;
        let snap = self.get_snapshot().await;
        let snap_json_ok = serde_json::to_string(&snap).is_ok();

        // Independent zune-jpeg round-trip decode check on a 1280x720 3-strip frame.
        let jpeg_roundtrip_decode_ok = {
            let synth = RawFrame {
                width: LIVE_MAX_WIDTH,
                height: LIVE_MAX_HEIGHT,
                rgba: vec![36u8; (LIVE_MAX_WIDTH * LIVE_MAX_HEIGHT * 4) as usize],
                bounds: PhysicalRect {
                    x: 0,
                    y: 0,
                    width: LIVE_MAX_WIDTH as i32,
                    height: LIVE_MAX_HEIGHT as i32,
                },
                captured_at_ms: 0,
                capture_latency_us: 0,
            };
            encode_frame_jpeg(&synth, EncodeOptions::default())
                .ok()
                .and_then(|enc| {
                    let mut dec = JpegDecoder::new(Cursor::new(&enc.jpeg_bytes));
                    let pixels = dec.decode().ok()?;
                    let dims = dec.dimensions()?;
                    Some(dims == (1280, 720) && pixels.len() == 1280 * 720 * 3)
                })
                .unwrap_or(false)
        };

        let audio_status = AudioEngine::probe_status();
        let verifier_ready = self.verifier.try_read().is_ok();
        let hotkey = self.settings.read().await.global_hotkey.clone();

        let all_ok = dpi_v2
            && keyring_ok
            && uia_ok
            && kill_switch_ok
            && windows_ok
            && snap_json_ok
            && jpeg_roundtrip_decode_ok
            && verifier_ready;

        serde_json::json!({
            "ok": all_ok,
            "version": env!("CARGO_PKG_VERSION"),
            "dpi_per_monitor_v2": dpi_v2,
            "jpeg_roundtrip_decode_ok": jpeg_roundtrip_decode_ok,
            "single_instance_enabled": true,
            "tray_ready": true,
            "global_hotkey": hotkey,
            "action_verifier_ready": verifier_ready,
            "audio_engine": audio_status,
            "keyring": { "ok": keyring_ok, "detail": keyring_detail },
            "uia_mta_responsive": uia_ok,
            "kill_switch": {
                "ok": kill_switch_ok,
                "hook_thread_id": hook_thread_id,
                "hook_installed": hook_thread_id != 0,
            },
            "windows": { "ok": windows_ok, "labels": windows },
            "ipc_snapshot_serializable": snap_json_ok,
            "capture_backend": self.capture.active_backend_kind(),
        })
    }

    async fn observe_ui_state(&self, mapper: &CoordinateMapper) -> ActionObservation {
        let cap = Arc::clone(&self.capture);
        let dhash = tokio::task::spawn_blocking(move || {
            cap.capture_primary()
                .ok()
                .map(|mut f| {
                    let h = DHash::from_frame(&f).0;
                    f.wipe();
                    h
                })
                .unwrap_or(0)
        })
        .await
        .unwrap_or(0);

        let a11y = Arc::clone(&self.a11y);
        let mapper_clone = mapper.clone();
        let (focused_node_id, window_title) = tokio::task::spawn_blocking(move || {
            match a11y.extract_foreground_tree(&mapper_clone, ExtractOptions::default()) {
                Ok(tree) => {
                    let fid = tree.nodes.iter().find(|n| n.is_focused).map(|n| n.id);
                    (fid, tree.window_title)
                }
                Err(_) => (None, String::new()),
            }
        })
        .await
        .unwrap_or((None, String::new()));

        ActionObservation {
            dhash,
            focused_node_id,
            window_title,
        }
    }

    pub async fn check_provider_health(&self) -> Result<String, String> {
        let settings = self.settings.read().await.clone();
        let provider = self.build_provider(&settings)?;
        provider.health_check().await.map_err(|e| e.to_string())
    }

    fn build_provider(&self, settings: &AgentSettings) -> Result<Arc<dyn AgentProvider>, String> {
        match settings.active_provider {
            ProviderKind::GeminiHelium | ProviderKind::GeminiLive => {
                let key = secrets::get_secret(SecretSlot::GeminiApiKey).unwrap_or_default();
                let p = GeminiHeliumProvider::new(key, &settings.gemini_helium_model)
                    .map_err(|e| e.to_string())?;
                Ok(Arc::new(p))
            }
            ProviderKind::LocalOpenAi => {
                let key = secrets::get_secret(SecretSlot::LocalApiKey);
                let p = LocalOpenAiProvider::new(LocalOpenAiConfig {
                    endpoint_url: settings.local_endpoint_url.clone(),
                    model: settings.local_model.clone(),
                    api_key: key,
                })
                .map_err(|e| e.to_string())?;
                Ok(Arc::new(p))
            }
        }
    }

    async fn start_live_session_if_gemini(&self) -> Result<(), String> {
        if self.live_session.read().await.is_some() {
            return Ok(());
        }
        let settings = self.settings.read().await.clone();
        if settings.active_provider != ProviderKind::GeminiLive {
            return Ok(());
        }
        let api_key = secrets::get_secret(SecretSlot::GeminiApiKey)
            .ok_or_else(|| "Gemini API key not configured in OS Keyring".to_string())?;

        let (in_tx, mut in_rx) = mpsc::channel::<LiveInboundEvent>(32);
        let thinking_level = match settings.gemini_thinking_level.to_ascii_lowercase().as_str() {
            "low" => ThinkingLevel::Low,
            "medium" => ThinkingLevel::Medium,
            _ => ThinkingLevel::Minimal,
        };
        let resumption_handle = self.last_resumption_handle.read().await.clone();
        let client = GeminiLiveClient::connect(
            LiveSessionConfig {
                api_key,
                model: settings.gemini_live_model.clone(),
                mode: settings.mode,
                custom_instructions: settings.custom_instructions.clone(),
                thinking_level,
                resumption_handle,
            },
            in_tx,
        )
        .await
        .map_err(|e| e.to_string())?;

        let client_for_rx = client.clone();
        let app = self.app.clone();
        let status = Arc::clone(&self.status_message);
        let audio = Arc::clone(&self.audio);
        let user_caption = Arc::clone(&self.user_caption);
        let assistant_caption = Arc::clone(&self.assistant_caption);
        let cancelled_tools = Arc::clone(&self.cancelled_tool_ids);
        let last_interrupted = Arc::clone(&self.last_interrupted_at_ms);
        let last_server_out = Arc::clone(&self.last_server_output_at_ms);
        let sm = Arc::clone(&self.state_machine);
        let snapshot_ctx = self.snapshot_handles();
        let live_holder = Arc::clone(&self.live_session);
        let resumption_holder = Arc::clone(&self.last_resumption_handle);

        tauri::async_runtime::spawn(async move {
            while let Some(ev) = in_rx.recv().await {
                match ev {
                    LiveInboundEvent::Ready => {
                        info!("Gemini Live session ready");
                        *status.write().await = "Gemini Live connected".into();
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::TextDelta(t) => {
                        last_server_out.store(now_unix_ms(), Ordering::Release);
                        *status.write().await = t;
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::InputTranscription(txt) => {
                        *user_caption.write().await = txt;
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::OutputTranscription(txt) => {
                        last_server_out.store(now_unix_ms(), Ordering::Release);
                        *assistant_caption.write().await = txt;
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::AudioPcm24k(pcm) => {
                        last_server_out.store(now_unix_ms(), Ordering::Release);
                        // Route strictly inside Rust directly to WASAPI playback ring buffer.
                        audio.enqueue_playback_pcm24k(&pcm);
                    }
                    LiveInboundEvent::ToolActions {
                        call_id,
                        reasoning,
                        actions,
                    } => {
                        last_server_out.store(now_unix_ms(), Ordering::Release);
                        if cancelled_tools.write().await.remove(&call_id) {
                            continue;
                        }
                        *status.write().await = if reasoning.is_empty() {
                            format!("Received {} live action(s)", actions.len())
                        } else {
                            reasoning
                        };
                        let annotations: Vec<OverlayAnnotation> =
                            actions.iter().filter_map(action_to_annotation).collect();
                        if !annotations.is_empty() {
                            emit_overlay(&app, &OverlayCommand::SetAnnotations { annotations });
                        }
                        let _ = client_for_rx
                            .send_tool_response(call_id, true, "dispatched".into())
                            .await;
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::ToolCallCancellation(ids) => {
                        let mut guard = cancelled_tools.write().await;
                        for id in ids {
                            guard.insert(id);
                        }
                    }
                    LiveInboundEvent::SessionResumption { handle, resumable } => {
                        if resumable {
                            if let Some(h) = handle {
                                *resumption_holder.write().await = Some(h);
                            }
                        }
                    }
                    LiveInboundEvent::GoAway {
                        time_left,
                        reconnect_handle,
                    } => {
                        warn!("Gemini Live goAway received (timeLeft={time_left:?})");
                        if let Some(h) = reconnect_handle {
                            *resumption_holder.write().await = Some(h);
                        }
                        *live_holder.write().await = None;
                        *status.write().await = "Gemini Live rotating session…".into();
                        emit_snapshot(&app, &snapshot_ctx).await;
                        break;
                    }
                    LiveInboundEvent::ReconnectRequested { reason, handle } => {
                        warn!("Gemini Live reconnect requested: {reason}");
                        if let Some(h) = handle {
                            *resumption_holder.write().await = Some(h);
                        }
                        *live_holder.write().await = None;
                        *status.write().await = format!("Reconnecting Live: {reason}");
                        emit_snapshot(&app, &snapshot_ctx).await;
                        break;
                    }
                    LiveInboundEvent::Interrupted => {
                        audio.flush_playback();
                        last_interrupted.store(now_unix_ms(), Ordering::Release);
                        let _ = sm.write().await.apply(TransitionEvent::StartListening);
                        emit_overlay(&app, &OverlayCommand::ClearAll);
                        *status.write().await = "Interrupted (barge-in)".into();
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::TurnComplete => {
                        emit_snapshot(&app, &snapshot_ctx).await;
                    }
                    LiveInboundEvent::Closed(reason) => {
                        error!("Gemini Live closed: {reason}");
                        *live_holder.write().await = None;
                        *status.write().await = format!("Live disconnected: {reason}");
                        emit_snapshot(&app, &snapshot_ctx).await;
                        break;
                    }
                }
            }
        });

        *self.live_session.write().await = Some(client);
        Ok(())
    }

    fn snapshot_handles(&self) -> SnapshotHandles {
        SnapshotHandles {
            sm: Arc::clone(&self.state_machine),
            settings: Arc::clone(&self.settings),
            modality: Arc::clone(&self.modality),
            router: Arc::clone(&self.router),
            audio: Arc::clone(&self.audio),
            last_latency_ms: Arc::clone(&self.last_latency_ms),
            capture_ms: Arc::clone(&self.capture_ms),
            a11y_ms: Arc::clone(&self.a11y_ms),
            model_ttft_ms: Arc::clone(&self.model_ttft_ms),
            action_ms: Arc::clone(&self.action_ms),
            verifier: Arc::clone(&self.verifier),
            needs_onboarding: Arc::clone(&self.needs_onboarding),
            frames_captured: Arc::clone(&self.frames_captured),
            frames_dropped_static: Arc::clone(&self.frames_dropped_static),
            status_message: Arc::clone(&self.status_message),
            active_window_title: Arc::clone(&self.active_window_title),
            mic_level_bits: Arc::clone(&self.mic_level_bits),
            user_caption: Arc::clone(&self.user_caption),
            assistant_caption: Arc::clone(&self.assistant_caption),
        }
    }

    pub async fn emit_current_snapshot(&self) {
        emit_snapshot(&self.app, &self.snapshot_handles()).await;
    }
}

struct SnapshotHandles {
    sm: Arc<RwLock<SessionStateMachine>>,
    settings: Arc<RwLock<AgentSettings>>,
    modality: Arc<RwLock<InputModality>>,
    router: Arc<HybridCascadeRouter>,
    audio: Arc<AudioEngine>,
    last_latency_ms: Arc<AtomicU64>,
    capture_ms: Arc<AtomicU64>,
    a11y_ms: Arc<AtomicU64>,
    model_ttft_ms: Arc<AtomicU64>,
    action_ms: Arc<AtomicU64>,
    verifier: Arc<RwLock<ActionVerifier>>,
    needs_onboarding: Arc<AtomicBool>,
    frames_captured: Arc<AtomicU64>,
    frames_dropped_static: Arc<AtomicU64>,
    status_message: Arc<RwLock<String>>,
    active_window_title: Arc<RwLock<String>>,
    mic_level_bits: Arc<AtomicU64>,
    user_caption: Arc<RwLock<String>>,
    assistant_caption: Arc<RwLock<String>>,
}

async fn build_snapshot(h: &SnapshotHandles) -> UiStateSnapshot {
    let state = h.sm.read().await.state().clone();
    let settings = h.settings.read().await.clone();
    let modality = *h.modality.read().await;
    let metrics = h.router.metrics();
    let stuck_recoveries = h.verifier.read().await.stuck_recoveries();
    let status_message = h.status_message.read().await.clone();
    let active_window_title = h.active_window_title.read().await.clone();
    let mic_level = f64::from_bits(h.mic_level_bits.load(Ordering::Relaxed)) as f32;
    let user_caption = h.user_caption.read().await.clone();
    let assistant_caption = h.assistant_caption.read().await.clone();

    UiStateSnapshot {
        state,
        mode: settings.mode,
        modality,
        provider: settings.active_provider,
        speed_preset: settings.speed_preset,
        last_latency_ms: h.last_latency_ms.load(Ordering::Relaxed),
        a11y_hit_rate: metrics.a11y_hit_rate(),
        frames_captured: h.frames_captured.load(Ordering::Relaxed),
        frames_dropped_static: h.frames_dropped_static.load(Ordering::Relaxed),
        status_message,
        active_window_title,
        mic_level,
        mic_muted: h.audio.is_muted(),
        user_caption,
        assistant_caption,
        telemetry: TelemetryMetrics {
            capture_ms: h.capture_ms.load(Ordering::Relaxed),
            a11y_ms: h.a11y_ms.load(Ordering::Relaxed),
            model_ttft_ms: h.model_ttft_ms.load(Ordering::Relaxed),
            action_ms: h.action_ms.load(Ordering::Relaxed),
            a11y_fast_path_hits: metrics.a11y_hits,
            vision_fallbacks: metrics.vlm_fallbacks,
            stuck_recoveries,
        },
        needs_onboarding: h.needs_onboarding.load(Ordering::Acquire),
        recording_mode: settings.recording_mode,
    }
}

fn action_target_point(action: &ActionCommand) -> Option<(u16, u16)> {
    match action {
        ActionCommand::Click { point, .. }
        | ActionCommand::DoubleClick { point, .. }
        | ActionCommand::RightClick { point, .. } => Some((point.x, point.y)),
        ActionCommand::Drag { to, .. } => Some((to.x, to.y)),
        _ => None,
    }
}

async fn emit_snapshot(app: &AppHandle, h: &SnapshotHandles) {
    let snap = build_snapshot(h).await;
    let _ = app.emit(EVENT_STATE_UPDATE, snap);
}

fn emit_overlay(app: &AppHandle, cmd: &OverlayCommand) {
    // Enforce Invariant 1 (< 5KB JSON payload) before pushing to WebView.
    match cmd.to_bounded_json() {
        Ok(_) => {
            let _ = app.emit(EVENT_OVERLAY_CMD, cmd);
        }
        Err(e) => warn!("dropped oversized overlay IPC packet: {e}"),
    }
}

fn action_to_annotation(action: &ActionCommand) -> Option<OverlayAnnotation> {
    match action {
        ActionCommand::Highlight { rect, label, color } => Some(OverlayAnnotation::Rect {
            id: Uuid::new_v4().to_string(),
            rect: *rect,
            color: color.clone().unwrap_or_else(|| "#38bdf8".into()),
            label: label.clone(),
            fill_opacity: 0.14,
        }),
        ActionCommand::DrawCircle {
            center,
            radius,
            label,
            color,
        } => Some(OverlayAnnotation::Ring {
            id: Uuid::new_v4().to_string(),
            center: *center,
            radius: (*radius).max(12),
            color: color.clone().unwrap_or_else(|| "#a78bfa".into()),
            label: label.clone(),
            pulse: true,
        }),
        ActionCommand::DrawArrow {
            from,
            to,
            label,
            color,
        } => Some(OverlayAnnotation::Arrow {
            id: Uuid::new_v4().to_string(),
            from: *from,
            to: *to,
            color: color.clone().unwrap_or_else(|| "#38bdf8".into()),
            label: label.clone(),
        }),
        ActionCommand::Callout { point, title, body } => Some(OverlayAnnotation::Callout {
            id: Uuid::new_v4().to_string(),
            anchor: *point,
            title: title.clone(),
            body: body.clone(),
            color: "#38bdf8".into(),
        }),
        _ => None,
    }
}

async fn execute_single_action(
    action: &ActionCommand,
    mapper: &CoordinateMapper,
    injector: &Arc<dyn InputInjector>,
    a11y: &Arc<dyn A11yBackend>,
    flags: &Arc<SafetyFlags>,
    app: &AppHandle,
) -> Result<String, String> {
    flags.check_can_inject().map_err(|e| e.to_string())?;

    if let ActionCommand::Click { point, .. } = action {
        emit_overlay(
            app,
            &OverlayCommand::SetAnnotations {
                annotations: vec![OverlayAnnotation::LaserCursor {
                    point: *point,
                    active: true,
                }],
            },
        );
    }

    match action {
        ActionCommand::Wait { ms } => {
            tokio::time::sleep(Duration::from_millis((*ms).min(5000))).await;
            Ok(format!("wait({ms}ms)"))
        }
        ActionCommand::ClearOverlay => {
            emit_overlay(app, &OverlayCommand::ClearAll);
            Ok("clear_overlay".into())
        }
        ActionCommand::Complete { summary } => Ok(format!("complete: {summary}")),
        ActionCommand::AskUser { question } => Ok(format!("ask_user: {question}")),
        other => {
            let action = other.clone();
            let mapper = mapper.clone();
            let injector = Arc::clone(injector);
            let a11y = Arc::clone(a11y);
            let flags = Arc::clone(flags);
            tokio::task::spawn_blocking(move || match action {
                ActionCommand::Click { point, button, label } => {
                    injector
                        .click(point, button, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!(
                        "click({}, {}) {}",
                        point.x,
                        point.y,
                        label.unwrap_or_default()
                    ))
                }
                ActionCommand::DoubleClick { point, label } => {
                    injector
                        .double_click(point, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!(
                        "double_click({}, {}) {}",
                        point.x,
                        point.y,
                        label.unwrap_or_default()
                    ))
                }
                ActionCommand::RightClick { point, label } => {
                    injector
                        .click(point, pilotzero_core::MouseButton::Right, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!(
                        "right_click({}, {}) {}",
                        point.x,
                        point.y,
                        label.unwrap_or_default()
                    ))
                }
                ActionCommand::Move { point } => {
                    injector
                        .move_cursor(point, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("move({}, {})", point.x, point.y))
                }
                ActionCommand::Drag { from, to } => {
                    injector
                        .drag(from, to, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("drag({},{})->({},{})", from.x, from.y, to.x, to.y))
                }
                ActionCommand::Scroll {
                    point,
                    direction,
                    amount,
                } => {
                    injector
                        .scroll(point, direction, amount, &mapper, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("scroll({direction:?}, {amount})"))
                }
                ActionCommand::TypeText { text, press_enter } => {
                    injector
                        .type_text(&text, press_enter, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("type_text({} chars)", text.len()))
                }
                ActionCommand::PressHotkey { modifiers, key } => {
                    injector
                        .press_hotkey(&modifiers, &key, &flags)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("hotkey({modifiers:?}+{key})"))
                }
                ActionCommand::InvokeA11y { node_id, name } => {
                    let synthetic = pilotzero_core::A11yNode {
                        id: node_id,
                        parent_id: None,
                        role: "button".into(),
                        name: name.clone(),
                        automation_id: String::new(),
                        value: None,
                        bounds: NormalizedRect {
                            x: 0,
                            y: 0,
                            width: 1000,
                            height: 1000,
                        },
                        is_enabled: true,
                        is_focused: false,
                        is_password: false,
                        can_invoke: true,
                        can_set_value: false,
                    };
                    a11y.invoke_node(&synthetic, &mapper)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("invoke_a11y('{name}')"))
                }
                ActionCommand::SetValueA11y {
                    node_id,
                    name,
                    value,
                } => {
                    let synthetic = pilotzero_core::A11yNode {
                        id: node_id,
                        parent_id: None,
                        role: "edit".into(),
                        name: name.clone(),
                        automation_id: String::new(),
                        value: None,
                        bounds: NormalizedRect {
                            x: 0,
                            y: 0,
                            width: 1000,
                            height: 1000,
                        },
                        is_enabled: true,
                        is_focused: false,
                        is_password: false,
                        can_invoke: false,
                        can_set_value: true,
                    };
                    a11y.set_node_value(&synthetic, &value, &mapper)
                        .map_err(|e| e.to_string())?;
                    Ok(format!("set_value_a11y('{name}')"))
                }
                _ => Ok("overlay_only".into()),
            })
            .await
            .map_err(|e| format!("input task panicked: {e}"))?
        }
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
