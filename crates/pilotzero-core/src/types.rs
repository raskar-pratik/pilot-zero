//! Core domain types shared across all Pilot Zero crates.

use crate::coords::{NormalizedPoint, NormalizedRect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    /// Autonomous execution: operates apps via A11y Tree + Vision + OS input.
    #[default]
    Act,
    /// Visual co-pilot: draws rings, arrows, and callouts without moving the cursor.
    Guide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputModality {
    #[default]
    Text,
    Voice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Gemini Live API full-duplex WebSocket streaming (`gemini-live-1` / `gemini-live-duplex-1`).
    GeminiLive,
    /// Gemini Helium structured fast planning/grounding (`gemini-helium`, `thinking_level: minimal`).
    #[default]
    GeminiHelium,
    /// Local OpenAI-compatible VLM (`Holo3-35B-A3B`, `MAI-UI-8B`, `Qwen3-VL-8B`).
    LocalOpenAi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeedPreset {
    Deliberate,
    #[default]
    Balanced,
    Fast,
}

impl SpeedPreset {
    /// Minimum delay between injected UI actions in milliseconds.
    pub fn action_settle_ms(self) -> u64 {
        match self {
            SpeedPreset::Deliberate => 450,
            SpeedPreset::Balanced => 160,
            SpeedPreset::Fast => 45,
        }
    }

    /// Target capture frame interval in milliseconds.
    pub fn capture_interval_ms(self) -> u64 {
        match self {
            SpeedPreset::Deliberate => 1500,
            SpeedPreset::Balanced => 1000,
            SpeedPreset::Fast => 500,
        }
    }

    /// Hamming distance threshold (0..=64) for 64-bit dHash frame change detection.
    pub fn dhash_threshold(self) -> u32 {
        match self {
            SpeedPreset::Deliberate => 3,
            SpeedPreset::Balanced => 5,
            SpeedPreset::Fast => 8,
        }
    }

    /// Whether to speculatively execute step 1 immediately after recognizing user intent.
    pub fn speculative_first_step(self) -> bool {
        matches!(self, SpeedPreset::Balanced | SpeedPreset::Fast)
    }

    /// JPEG quality used for in-RAM VLM frame encoding.
    pub fn jpeg_quality(self) -> u8 {
        match self {
            SpeedPreset::Deliberate => 82,
            SpeedPreset::Balanced => 72,
            SpeedPreset::Fast => 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyModifier {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

/// Canonical actions emitted by the A11y router or LLM providers.
/// Every coordinate is strictly normalized in `[0, 1000]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionCommand {
    Click {
        point: NormalizedPoint,
        #[serde(default = "default_left_button")]
        button: MouseButton,
        #[serde(default)]
        label: Option<String>,
    },
    DoubleClick {
        point: NormalizedPoint,
        #[serde(default)]
        label: Option<String>,
    },
    RightClick {
        point: NormalizedPoint,
        #[serde(default)]
        label: Option<String>,
    },
    Move {
        point: NormalizedPoint,
    },
    Drag {
        from: NormalizedPoint,
        to: NormalizedPoint,
    },
    Scroll {
        point: NormalizedPoint,
        direction: ScrollDirection,
        #[serde(default = "default_scroll_amount")]
        amount: i32,
    },
    TypeText {
        text: String,
        #[serde(default)]
        press_enter: bool,
    },
    PressHotkey {
        #[serde(default)]
        modifiers: Vec<HotkeyModifier>,
        key: String,
    },
    InvokeA11y {
        node_id: u32,
        name: String,
    },
    SetValueA11y {
        node_id: u32,
        name: String,
        value: String,
    },
    Wait {
        ms: u64,
    },
    /// Guide Mode overlay drawing primitives (zero cursor movement).
    Highlight {
        rect: NormalizedRect,
        label: Option<String>,
        color: Option<String>,
    },
    DrawCircle {
        center: NormalizedPoint,
        radius: u16,
        label: Option<String>,
        color: Option<String>,
    },
    DrawArrow {
        from: NormalizedPoint,
        to: NormalizedPoint,
        label: Option<String>,
        color: Option<String>,
    },
    Callout {
        point: NormalizedPoint,
        title: String,
        body: String,
    },
    ClearOverlay,
    AskUser {
        question: String,
    },
    Complete {
        summary: String,
    },
}

fn default_left_button() -> MouseButton {
    MouseButton::Left
}

fn default_scroll_amount() -> i32 {
    3
}

/// Compact semantic node extracted from OS Accessibility APIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct A11yNode {
    pub id: u32,
    pub parent_id: Option<u32>,
    pub role: String,
    pub name: String,
    #[serde(default)]
    pub automation_id: String,
    #[serde(default)]
    pub value: Option<String>,
    pub bounds: NormalizedRect,
    pub is_enabled: bool,
    pub is_focused: bool,
    pub is_password: bool,
    pub can_invoke: bool,
    pub can_set_value: bool,
}

/// Snapshot of the foreground window's accessibility tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct A11yTree {
    pub window_title: String,
    pub process_name: String,
    pub window_bounds: NormalizedRect,
    pub nodes: Vec<A11yNode>,
    pub captured_at_ms: u64,
    pub extraction_time_us: u64,
}

impl A11yTree {
    pub fn empty(window_title: impl Into<String>, process_name: impl Into<String>) -> Self {
        Self {
            window_title: window_title.into(),
            process_name: process_name.into(),
            window_bounds: NormalizedRect {
                x: 0,
                y: 0,
                width: 1000,
                height: 1000,
            },
            nodes: Vec::new(),
            captured_at_ms: 0,
            extraction_time_us: 0,
        }
    }

    pub fn find_by_id(&self, id: u32) -> Option<&A11yNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Produces a compact textual digest (< 4KB) suitable for low-latency LLM prompts.
    pub fn to_compact_digest(&self, max_nodes: usize) -> String {
        let mut out = format!(
            "WINDOW: \"{}\" (proc: {})\n",
            self.window_title, self.process_name
        );
        for node in self.nodes.iter().take(max_nodes) {
            if node.name.trim().is_empty() && node.automation_id.trim().is_empty() {
                continue;
            }
            let c = node.bounds.center();
            let flags = format!(
                "{}{}{}{}",
                if node.is_focused { "F" } else { "" },
                if node.is_password { "P" } else { "" },
                if node.can_invoke { "I" } else { "" },
                if node.can_set_value { "V" } else { "" },
            );
            let line = format!(
                "#{} [{}] \"{}\" ({},{}) [{}]\n",
                node.id,
                node.role,
                truncate_chars(&node.name, 48),
                c.x,
                c.y,
                flags
            );
            if out.len() + line.len() > 3800 {
                break;
            }
            out.push_str(&line);
        }
        out
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Persisted non-secret user settings. API keys live strictly in the OS keyring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSettings {
    pub active_provider: ProviderKind,
    pub mode: AgentMode,
    pub speed_preset: SpeedPreset,
    pub gemini_live_model: String,
    pub gemini_helium_model: String,
    #[serde(default = "default_thinking_level")]
    pub gemini_thinking_level: String,
    pub local_endpoint_url: String,
    pub local_model: String,
    pub whisper_endpoint_url: String,
    pub enable_a11y_fast_path: bool,
    pub enable_safety_gate: bool,
    pub human_preemption_distance_px: u32,
    pub kill_switch_double_esc_ms: u64,
    pub debug_trace_enabled: bool,
    #[serde(default = "default_global_hotkey")]
    pub global_hotkey: String,
    #[serde(default)]
    pub autostart_enabled: bool,
    #[serde(default)]
    pub recording_mode: bool,
    pub custom_instructions: String,
}

fn default_thinking_level() -> String {
    "minimal".to_string()
}

fn default_global_hotkey() -> String {
    "Ctrl+Shift+Space".to_string()
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            active_provider: ProviderKind::GeminiHelium,
            mode: AgentMode::Act,
            speed_preset: SpeedPreset::Balanced,
            gemini_live_model: "gemini-live-1".to_string(),
            gemini_helium_model: "gemini-helium".to_string(),
            gemini_thinking_level: default_thinking_level(),
            local_endpoint_url: "http://127.0.0.1:11434/v1".to_string(),
            local_model: "Holo3-35B-A3B".to_string(),
            whisper_endpoint_url: "http://127.0.0.1:8081/inference".to_string(),
            enable_a11y_fast_path: true,
            enable_safety_gate: true,
            human_preemption_distance_px: 15,
            kill_switch_double_esc_ms: 1000,
            debug_trace_enabled: false,
            global_hotkey: default_global_hotkey(),
            autostart_enabled: false,
            recording_mode: false,
            custom_instructions: String::new(),
        }
    }
}
