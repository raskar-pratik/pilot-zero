import { create } from 'zustand';
import { ipc, isTauriRuntime } from './ipc';
import {
  DEFAULT_SNAPSHOT,
  type AgentMode,
  type ApprovalBanner,
  type InputModality,
  type OverlayAnnotation,
  type OverlayCommand,
  type ProviderKind,
  type UiStateSnapshot,
} from './types';

interface PilotZeroStore {
  snapshot: UiStateSnapshot;
  annotations: OverlayAnnotation[];
  approvalBanner: ApprovalBanner | null;
  error: string | null;
  setSnapshot: (snap: UiStateSnapshot) => void;
  applyOverlayCommand: (cmd: OverlayCommand) => void;
  setError: (err: string | null) => void;
  initListeners: () => Promise<() => void>;
  submitText: (text: string) => Promise<void>;
  switchMode: (mode: AgentMode) => Promise<void>;
  switchModality: (modality: InputModality) => Promise<void>;
  switchProvider: (provider: ProviderKind) => Promise<void>;
  approve: (id: string) => Promise<void>;
  reject: (id: string) => Promise<void>;
  resume: () => Promise<void>;
  kill: () => Promise<void>;
  reset: () => Promise<void>;
  openSettings: () => Promise<void>;
}

export const usePilotZeroStore = create<PilotZeroStore>((set) => ({
  snapshot: DEFAULT_SNAPSHOT,
  annotations: [],
  approvalBanner: null,
  error: null,

  setSnapshot: (snapshot) => set({ snapshot, error: null }),
  setError: (error) => set({ error }),

  applyOverlayCommand: (cmd) => {
    switch (cmd.cmd) {
      case 'set_annotations':
        set({ annotations: cmd.annotations });
        break;
      case 'show_approval':
        set({ approvalBanner: cmd.banner });
        break;
      case 'clear_approval':
        set({ approvalBanner: null });
        break;
      case 'clear_all':
        set({ annotations: [], approvalBanner: null });
        break;
    }
  },

  initListeners: async () => {
    if (!isTauriRuntime()) {
      return () => {};
    }
    const initial = await ipc.getSnapshot().catch(() => null);
    if (initial) {
      set({ snapshot: initial });
    }
    const unState = await ipc.onStateUpdate((snap) => set({ snapshot: snap }));
    const unOverlay = await ipc.onOverlayCommand((cmd) => {
      usePilotZeroStore.getState().applyOverlayCommand(cmd);
    });
    return () => {
      unState();
      unOverlay();
    };
  },

  submitText: async (text) => {
    if (!isTauriRuntime()) return;
    try {
      set({ error: null });
      await ipc.submitInstruction(text);
    } catch (e) {
      set({ error: e instanceof Error ? e.message : String(e) });
    }
  },

  switchMode: async (mode) => {
    if (!isTauriRuntime()) return;
    await ipc.setMode(mode);
  },

  switchModality: async (modality) => {
    if (!isTauriRuntime()) return;
    try {
      set({ error: null });
      await ipc.setModality(modality);
    } catch (e) {
      set({ error: e instanceof Error ? e.message : String(e) });
    }
  },

  switchProvider: async (provider) => {
    if (!isTauriRuntime()) return;
    await ipc.setProvider(provider);
  },

  approve: async (id) => {
    if (!isTauriRuntime()) return;
    await ipc.approveAction(id);
  },

  reject: async (id) => {
    if (!isTauriRuntime()) return;
    await ipc.rejectAction(id);
  },

  resume: async () => {
    if (!isTauriRuntime()) return;
    await ipc.resumeSession();
  },

  kill: async () => {
    if (!isTauriRuntime()) return;
    await ipc.triggerKillSwitch();
  },

  reset: async () => {
    if (!isTauriRuntime()) return;
    await ipc.resetSession();
  },

  openSettings: async () => {
    if (!isTauriRuntime()) return;
    await ipc.openSettingsWindow();
  },
}));
