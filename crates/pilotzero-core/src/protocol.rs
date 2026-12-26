//! Lightweight JSON wire protocol shared between Rust actors and WebView frontend.
//! Invariant 1: Every overlay and UI payload MUST stay well below 5KB. Zero raw frames.

use crate::coords::{NormalizedPoint, NormalizedRect};
use crate::state::AgentState;
use crate::types::{AgentMode, InputModality, ProviderKind, SpeedPreset};
use serde::{Deserialize, Serialize};

/// Hard cap enforced on serialized WebView IPC overlay commands (Invariant 1).
pub const MAX_OVERLAY_PAYLOAD_BYTES: usize = 5 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyTier {
    /// Tier 1: Deterministic rule engine check passed automatically.
    Low,
    /// Tier 2: High-risk or irreversible action requiring explicit Enter/Esc human gate.
    High,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum OverlayAnnotation {
    Ring {
        id: String,
        center: NormalizedPoint,
        radius: u16,
        color: String,
        label: Option<String>,
        pulse: bool,
    },
    Rect {
        id: String,
        rect: NormalizedRect,
        color: String,
        label: Option<String>,
        fill_opacity: f32,
    },
    Arrow {
        id: String,
        from: NormalizedPoint,
        to: NormalizedPoint,
        color: String,
        label: Option<String>,
    },
    Callout {
        id: String,
        anchor: NormalizedPoint,
        title: String,
        body: String,
        color: String,
    },
    LaserCursor {
        point: NormalizedPoint,
        active: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalBanner {
    pub approval_id: String,
    pub tier: SafetyTier,
    pub category: String,
    pub reason: String,
    pub action_summary: String,
    pub target_rect: Option<NormalizedRect>,
    pub expires_at_ms: u64,
}

/// Overlay HUD command packet pushed from Rust to the transparent overlay WebView.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum OverlayCommand {
    SetAnnotations {
        annotations: Vec<OverlayAnnotation>,
    },
    ShowApproval {
        banner: ApprovalBanner,
    },
    ClearApproval,
    ClearAll,
}

impl OverlayCommand {
    /// Serializes while asserting Invariant 1 (< 5KB JSON payload).
    pub fn to_bounded_json(&self) -> Result<String, String> {
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if json.len() > MAX_OVERLAY_PAYLOAD_BYTES {
            return Err(format!(
                "overlay payload exceeded {} bytes invariant (got {} bytes)",
                MAX_OVERLAY_PAYLOAD_BYTES,
                json.len()
            ));
        }
        Ok(json)
    }
}

/// Live latency & routing telemetry streamed inside `UiStateSnapshot` (< 5 KB invariant).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryMetrics {
    pub capture_ms: u64,
    pub a11y_ms: u64,
    pub model_ttft_ms: u64,
    pub action_ms: u64,
    pub a11y_fast_path_hits: u64,
    pub vision_fallbacks: u64,
    pub stuck_recoveries: u64,
}

/// Compact UI state snapshot pushed to Command Pill and Settings windows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiStateSnapshot {
    pub state: AgentState,
    pub mode: AgentMode,
    pub modality: InputModality,
    pub provider: ProviderKind,
    pub speed_preset: SpeedPreset,
    pub last_latency_ms: u64,
    pub a11y_hit_rate: f32,
    pub frames_captured: u64,
    pub frames_dropped_static: u64,
    pub status_message: String,
    pub active_window_title: String,
    pub mic_level: f32,
    #[serde(default)]
    pub mic_muted: bool,
    #[serde(default)]
    pub user_caption: String,
    #[serde(default)]
    pub assistant_caption: String,
    #[serde(default)]
    pub telemetry: TelemetryMetrics,
    #[serde(default)]
    pub needs_onboarding: bool,
    #[serde(default)]
    pub recording_mode: bool,
}

impl Default for UiStateSnapshot {
    fn default() -> Self {
        Self {
            state: AgentState::Idle,
            mode: AgentMode::Act,
            modality: InputModality::Text,
            provider: ProviderKind::GeminiHelium,
            speed_preset: SpeedPreset::Balanced,
            last_latency_ms: 0,
            a11y_hit_rate: 0.0,
            frames_captured: 0,
            frames_dropped_static: 0,
            status_message: "Ready".into(),
            active_window_title: String::new(),
            mic_level: 0.0,
            mic_muted: false,
            user_caption: String::new(),
            assistant_caption: String::new(),
            telemetry: TelemetryMetrics::default(),
            needs_onboarding: false,
            recording_mode: false,
        }
    }
}

/// Commands issued from the frontend windows into the Rust runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum ClientRequest {
    SubmitText { text: String },
    SetMode { mode: AgentMode },
    SetModality { modality: InputModality },
    SetProvider { provider: ProviderKind },
    ApproveAction { approval_id: String },
    RejectAction { approval_id: String },
    ResumeSession,
    TriggerKillSwitch,
    ResetSession,
}
