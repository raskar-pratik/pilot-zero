export type AgentMode = 'act' | 'guide';
export type InputModality = 'text' | 'voice';
export type ProviderKind = 'gemini_live' | 'gemini_helium' | 'local_open_ai';
export type SpeedPreset = 'deliberate' | 'balanced' | 'fast';
export type SafetyTier = 'low' | 'high';
export type SecretSlot = 'gemini_api_key' | 'local_api_key';

export interface NormalizedPoint {
  x: number;
  y: number;
}

export interface NormalizedRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type AgentState =
  | { kind: 'idle' }
  | { kind: 'listening' }
  | { kind: 'thinking'; instruction: string }
  | { kind: 'acting'; step: number; summary: string }
  | { kind: 'guiding'; summary: string }
  | {
      kind: 'awaiting_approval';
      approval_id: string;
      tier: SafetyTier;
      category: string;
      reason: string;
      action_summary: string;
      target_rect: NormalizedRect | null;
      expires_at_ms: number;
    }
  | { kind: 'paused_by_human'; reason: string; paused_at_ms: number }
  | { kind: 'killed'; at_ms: number }
  | { kind: 'error'; code: string; message: string };

export interface TelemetryMetrics {
  capture_ms: number;
  a11y_ms: number;
  model_ttft_ms: number;
  action_ms: number;
  a11y_fast_path_hits: number;
  vision_fallbacks: number;
  stuck_recoveries: number;
}

export interface OllamaPullProgress {
  model: string;
  status: string;
  completed: number;
  total: number;
  percent: number;
  done: boolean;
}

export interface UiStateSnapshot {
  state: AgentState;
  mode: AgentMode;
  modality: InputModality;
  provider: ProviderKind;
  speed_preset: SpeedPreset;
  last_latency_ms: number;
  a11y_hit_rate: number;
  frames_captured: number;
  frames_dropped_static: number;
  status_message: string;
  active_window_title: string;
  mic_level: number;
  mic_muted: boolean;
  user_caption: string;
  assistant_caption: string;
  telemetry: TelemetryMetrics;
  needs_onboarding: boolean;
  recording_mode: boolean;
}

export interface AgentSettings {
  active_provider: ProviderKind;
  mode: AgentMode;
  speed_preset: SpeedPreset;
  gemini_live_model: string;
  gemini_helium_model: string;
  gemini_thinking_level: 'minimal' | 'low' | 'medium';
  local_endpoint_url: string;
  local_model: string;
  whisper_endpoint_url: string;
  enable_a11y_fast_path: boolean;
  enable_safety_gate: boolean;
  human_preemption_distance_px: number;
  kill_switch_double_esc_ms: number;
  debug_trace_enabled: boolean;
  global_hotkey: string;
  autostart_enabled: boolean;
  recording_mode: boolean;
  custom_instructions: string;
}

export interface DiscoveredLocalModel {
  backend: string;
  endpoint_url: string;
  model_id: string;
  is_vision_capable: boolean;
  priority_rank: number;
}

export interface SecretStatus {
  has_gemini_key: boolean;
  has_local_key: boolean;
}

export type OverlayAnnotation =
  | {
      shape: 'ring';
      id: string;
      center: NormalizedPoint;
      radius: number;
      color: string;
      label: string | null;
      pulse: boolean;
    }
  | {
      shape: 'rect';
      id: string;
      rect: NormalizedRect;
      color: string;
      label: string | null;
      fill_opacity: number;
    }
  | {
      shape: 'arrow';
      id: string;
      from: NormalizedPoint;
      to: NormalizedPoint;
      color: string;
      label: string | null;
    }
  | {
      shape: 'callout';
      id: string;
      anchor: NormalizedPoint;
      title: string;
      body: string;
      color: string;
    }
  | {
      shape: 'laser_cursor';
      point: NormalizedPoint;
      active: boolean;
    };

export interface ApprovalBanner {
  approval_id: string;
  tier: SafetyTier;
  category: string;
  reason: string;
  action_summary: string;
  target_rect: NormalizedRect | null;
  expires_at_ms: number;
}

export type OverlayCommand =
  | { cmd: 'set_annotations'; annotations: OverlayAnnotation[] }
  | { cmd: 'show_approval'; banner: ApprovalBanner }
  | { cmd: 'clear_approval' }
  | { cmd: 'clear_all' };

export const DEFAULT_SETTINGS: AgentSettings = {
  active_provider: 'gemini_helium',
  mode: 'act',
  speed_preset: 'balanced',
  gemini_live_model: 'gemini-live-1',
  gemini_helium_model: 'gemini-helium',
  gemini_thinking_level: 'minimal',
  local_endpoint_url: 'http://127.0.0.1:11434/v1',
  local_model: 'Holo3-35B-A3B',
  whisper_endpoint_url: 'http://127.0.0.1:8081/inference',
  enable_a11y_fast_path: true,
  enable_safety_gate: true,
  human_preemption_distance_px: 15,
  kill_switch_double_esc_ms: 1000,
  debug_trace_enabled: false,
  global_hotkey: 'Ctrl+Shift+Space',
  autostart_enabled: false,
  recording_mode: false,
  custom_instructions: '',
};

export const DEFAULT_SNAPSHOT: UiStateSnapshot = {
  state: { kind: 'idle' },
  mode: 'act',
  modality: 'text',
  provider: 'gemini_helium',
  speed_preset: 'balanced',
  last_latency_ms: 0,
  a11y_hit_rate: 0,
  frames_captured: 0,
  frames_dropped_static: 0,
  status_message: 'Ready',
  active_window_title: '',
  mic_level: 0,
  mic_muted: false,
  user_caption: '',
  assistant_caption: '',
  telemetry: {
    capture_ms: 0,
    a11y_ms: 0,
    model_ttft_ms: 0,
    action_ms: 0,
    a11y_fast_path_hits: 0,
    vision_fallbacks: 0,
    stuck_recoveries: 0,
  },
  needs_onboarding: false,
  recording_mode: false,
};
