import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AgentMode,
  AgentSettings,
  DiscoveredLocalModel,
  InputModality,
  OllamaPullProgress,
  OverlayCommand,
  ProviderKind,
  SecretSlot,
  SecretStatus,
  UiStateSnapshot,
} from './types';

export const EVENT_STATE_UPDATE = 'pilotzero://state';
export const EVENT_OVERLAY_CMD = 'pilotzero://overlay';
export const EVENT_OLLAMA_PULL = 'pilotzero://ollama-pull';

export const isTauriRuntime = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const ipc = {
  getSnapshot: () => invoke<UiStateSnapshot>('get_snapshot'),
  submitInstruction: (text: string) => invoke<void>('submit_instruction', { text }),
  setMode: (mode: AgentMode) => invoke<void>('set_mode', { mode }),
  setModality: (modality: InputModality) => invoke<void>('set_modality', { modality }),
  setProvider: (provider: ProviderKind) => invoke<void>('set_provider', { provider }),
  setMicMuted: (muted: boolean) => invoke<void>('set_mic_muted', { muted }),
  pushMicPcm16: (pcm16: number[]) => invoke<void>('push_mic_pcm16', { pcm16 }),
  approveAction: (approvalId: string) => invoke<void>('approve_action', { approvalId }),
  rejectAction: (approvalId: string) => invoke<void>('reject_action', { approvalId }),
  resumeSession: () => invoke<void>('resume_session'),
  triggerKillSwitch: () => invoke<void>('trigger_kill_switch'),
  resetSession: () => invoke<void>('reset_session'),
  getSettings: () => invoke<AgentSettings>('get_settings'),
  updateSettings: (settings: AgentSettings) => invoke<void>('update_settings', { settings }),
  setGlobalHotkey: (hotkey: string) => invoke<void>('set_global_hotkey', { hotkey }),
  setAutostart: (enabled: boolean) => invoke<void>('set_autostart', { enabled }),
  setRecordingMode: (enabled: boolean) => invoke<void>('set_recording_mode', { enabled }),
  runUiPreview: () => invoke<void>('run_ui_preview'),
  getSecretStatus: () => invoke<SecretStatus>('get_secret_status'),
  saveSecret: (slot: SecretSlot, value: string) =>
    invoke<SecretStatus>('save_secret', { slot, value }),
  deleteSecret: (slot: SecretSlot) => invoke<SecretStatus>('delete_secret', { slot }),
  checkProviderHealth: () => invoke<string>('check_provider_health'),
  discoverLocalModels: () => invoke<DiscoveredLocalModel[]>('discover_local_models'),
  pullOllamaModel: (modelTag: string) => invoke<void>('pull_ollama_model', { modelTag }),
  openSettingsWindow: () => invoke<void>('open_settings_window'),
  resizeCommandPill: (width: number, height: number) =>
    invoke<void>('resize_command_pill', { width, height }),

  onStateUpdate: (cb: (snap: UiStateSnapshot) => void): Promise<UnlistenFn> =>
    listen<UiStateSnapshot>(EVENT_STATE_UPDATE, (ev) => cb(ev.payload)),

  onOverlayCommand: (cb: (cmd: OverlayCommand) => void): Promise<UnlistenFn> =>
    listen<OverlayCommand>(EVENT_OVERLAY_CMD, (ev) => cb(ev.payload)),

  onOllamaPull: (cb: (prog: OllamaPullProgress) => void): Promise<UnlistenFn> =>
    listen<OllamaPullProgress>(EVENT_OLLAMA_PULL, (ev) => cb(ev.payload)),
};
