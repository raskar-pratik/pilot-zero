import { useEffect, useState, type FormEvent } from 'react';
import {
  IconCheck,
  IconClose,
  IconMic,
  IconMicOff,
  IconPlayPreview,
  IconRefresh,
  IconSend,
  IconSettings,
  IconStop,
} from '@/components/Icons';
import { Kbd } from '@/components/Kbd';
import { PilotZeroMark } from '@/components/PilotZeroMark';
import { ipc, isTauriRuntime } from '@/lib/ipc';
import { usePilotZeroStore } from '@/lib/store';
import type { ProviderKind } from '@/lib/types';

const PROVIDER_LABELS: Record<ProviderKind, string> = {
  gemini_live: 'LIVE',
  gemini_helium: 'HELIUM',
  local_open_ai: 'LOCAL',
};

const PROVIDER_ORDER: ProviderKind[] = ['gemini_helium', 'gemini_live', 'local_open_ai'];
const METER_WEIGHTS = [0.35, 0.72, 1.0, 0.8, 0.45];

export function CommandPillApp() {
  const {
    snapshot,
    error,
    initListeners,
    submitText,
    switchMode,
    switchModality,
    switchProvider,
    approve,
    reject,
    resume,
    kill,
    reset,
    openSettings,
  } = usePilotZeroStore();

  const [input, setInput] = useState('');

  useEffect(() => {
    let cleanup = () => {};
    void initListeners().then((fn) => {
      cleanup = fn;
    });
    return () => cleanup();
  }, [initListeners]);

  const isBusy =
    snapshot.state.kind === 'thinking' ||
    snapshot.state.kind === 'acting' ||
    snapshot.state.kind === 'guiding' ||
    snapshot.state.kind === 'listening';

  const captionText = snapshot.assistant_caption
    ? snapshot.assistant_caption
    : snapshot.user_caption
      ? snapshot.user_caption
      : '';

  const showCaptionRow = (isBusy || snapshot.modality === 'voice') && (captionText.length > 0 || isBusy);

  const showBanner =
    snapshot.state.kind === 'awaiting_approval' ||
    snapshot.state.kind === 'paused_by_human' ||
    snapshot.state.kind === 'killed' ||
    (snapshot.needs_onboarding && snapshot.state.kind === 'idle') ||
    Boolean(error);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const height = showBanner ? 118 : showCaptionRow ? 88 : 60;
    void ipc.resizeCommandPill(640, height).catch(() => {});
  }, [showBanner, showCaptionRow]);

  const toggleVoiceOrMute = async () => {
    if (snapshot.modality !== 'voice') {
      await switchModality('voice');
      if (isTauriRuntime()) {
        await ipc.setMicMuted(false).catch(() => {});
      }
      return;
    }
    if (isTauriRuntime()) {
      await ipc.setMicMuted(!snapshot.mic_muted).catch(() => {});
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = input.trim();
    if (!trimmed) return;
    setInput('');
    await submitText(trimmed);
  };

  const cycleProvider = () => {
    const idx = PROVIDER_ORDER.indexOf(snapshot.provider);
    const next = PROVIDER_ORDER[(idx + 1) % PROVIDER_ORDER.length] ?? 'gemini_helium';
    void switchProvider(next);
  };

  const statusSquareColor =
    snapshot.state.kind === 'killed' || snapshot.state.kind === 'awaiting_approval'
      ? 'bg-[#FF4F00]'
      : snapshot.state.kind === 'paused_by_human'
        ? 'bg-[#D97706]'
        : isBusy
          ? 'bg-[#FF4F00]'
          : 'bg-[#8E8E93]';

  const micNorm = Math.min(1, snapshot.mic_level * 2.4);

  return (
    <div className="flex h-full w-full flex-col items-center justify-start px-2 pt-2 select-none">
      <div className="pz-command-bar flex w-full max-w-[624px] flex-col px-2 py-1.5 text-[#F4F4F0]">
        {/* Primary hardware strip */}
        <div className="flex h-[40px] items-center gap-2">
          {/* Left rail: drag handle + Swiss mark + segmented ACT / GUIDE */}
          <div
            data-tauri-drag-region
            className="flex shrink-0 cursor-grab items-center gap-1.5 pl-0.5 active:cursor-grabbing"
            title={snapshot.status_message}
          >
            <PilotZeroMark size={20} className="shrink-0" />
            <span className={`h-[6px] w-[6px] shrink-0 ${statusSquareColor}`} />
          </div>

          <div
            className="flex shrink-0 items-center rounded-[4px] border border-[#27272A] bg-[#18181B] p-[2px]"
            role="group"
            aria-label="Operating mode"
          >
            <button
              type="button"
              onClick={() => void switchMode('act')}
              className={`pz-btn rounded-[2px] px-2 py-[3px] font-mono text-[10px] font-semibold tracking-wider ${
                snapshot.mode === 'act'
                  ? 'bg-[#F4F4F0] text-[#111113]'
                  : 'text-[#8E8E93] hover:text-[#F4F4F0]'
              }`}
            >
              ACT
            </button>
            <button
              type="button"
              onClick={() => void switchMode('guide')}
              className={`pz-btn rounded-[2px] px-2 py-[3px] font-mono text-[10px] font-semibold tracking-wider ${
                snapshot.mode === 'guide'
                  ? 'bg-[#F4F4F0] text-[#111113]'
                  : 'text-[#8E8E93] hover:text-[#F4F4F0]'
              }`}
            >
              GUIDE
            </button>
          </div>

          {/* Center command input */}
          <form onSubmit={(e) => void handleSubmit(e)} className="flex min-w-0 flex-1 items-center gap-1">
            <input
              type="text"
              value={input}
              onChange={(e) => setInput(e.target.value)}
              placeholder={
                snapshot.modality === 'voice'
                  ? snapshot.mic_muted
                    ? 'Mic muted — type command or unmute'
                    : 'Listening on default input device'
                  : snapshot.mode === 'guide'
                    ? 'Enter target to highlight'
                    : 'Enter desktop command'
              }
              className="h-8 min-w-0 flex-1 bg-transparent px-1.5 text-[13px] tracking-[-0.01em] text-[#F4F4F0] caret-[#FF4F00] placeholder-[#8E8E93] outline-none"
              autoFocus
            />
            {input.trim().length > 0 && (
              <button
                type="submit"
                className="pz-btn flex h-7 w-7 shrink-0 items-center justify-center rounded-[4px] bg-[#F4F4F0] text-[#111113] hover:opacity-90"
                title="Send command"
              >
                <IconSend size={14} />
              </button>
            )}
          </form>

          {/* REC indicator when Recording Mode is active */}
          {snapshot.recording_mode && (
            <div
              className="flex shrink-0 items-center gap-1 rounded-[4px] border border-[#27272A] bg-[#18181B] px-1.5 py-[3px]"
              title="Recording Mode active: HUD visible to screen capture"
            >
              <span className="h-[6px] w-[6px] bg-[#FF4F00]" />
              <span className="font-mono text-[10px] font-semibold tracking-wider text-[#F4F4F0]">
                REC
              </span>
            </div>
          )}

          {/* 5-bar flat vertical audio level meter (peaks to #FF4F00) */}
          {snapshot.modality === 'voice' && (
            <div
              className="flex h-6 shrink-0 items-end gap-[2px] rounded-[4px] border border-[#27272A] bg-[#18181B] px-1.5 py-[4px]"
              title={`Input level ${Math.round(micNorm * 100)}%`}
            >
              {METER_WEIGHTS.map((weight, idx) => {
                const level = snapshot.mic_muted ? 0 : micNorm * weight;
                const barH = Math.max(2, Math.round(level * 14));
                const isPeak = !snapshot.mic_muted && level > 0.58;
                return (
                  <span
                    key={idx}
                    className={`w-[2px] transition-all duration-75 ${
                      snapshot.mic_muted
                        ? 'bg-[#2E2E32]'
                        : isPeak
                          ? 'bg-[#FF4F00]'
                          : 'bg-[#F4F4F0]'
                    }`}
                    style={{ height: `${barH}px` }}
                  />
                );
              })}
            </div>
          )}

          {/* Provider selector */}
          <button
            type="button"
            onClick={cycleProvider}
            className="pz-btn flex h-7 shrink-0 items-center gap-1.5 rounded-[4px] border border-[#27272A] bg-[#18181B] px-2 font-mono text-[10px] font-medium tracking-wider text-[#F4F4F0] hover:bg-[#1C1C1F]"
            title="Cycle provider (Helium / Live / Local)"
          >
            <span>{PROVIDER_LABELS[snapshot.provider]}</span>
            {snapshot.last_latency_ms > 0 && (
              <span className="text-[#8E8E93]">{snapshot.last_latency_ms}ms</span>
            )}
          </button>

          {/* Right action controls */}
          <div className="flex shrink-0 items-center gap-1">
            <button
              type="button"
              onClick={() => void toggleVoiceOrMute()}
              className={`pz-btn flex h-7 w-7 items-center justify-center rounded-[4px] border ${
                snapshot.modality === 'voice' && !snapshot.mic_muted
                  ? 'border-[#FF4F00] bg-[#FF4F00] text-[#111113]'
                  : snapshot.modality === 'voice' && snapshot.mic_muted
                    ? 'border-[#27272A] bg-[#1C1C1F] text-[#FF4F00]'
                    : 'border-transparent bg-transparent text-[#8E8E93] hover:bg-[#1C1C1F] hover:text-[#F4F4F0]'
              }`}
              title={
                snapshot.modality !== 'voice'
                  ? 'Enable voice input'
                  : snapshot.mic_muted
                    ? 'Unmute microphone'
                    : 'Mute microphone'
              }
            >
              {snapshot.modality === 'voice' && snapshot.mic_muted ? (
                <IconMicOff size={15} />
              ) : (
                <IconMic size={15} />
              )}
            </button>

            {isBusy ? (
              <div className="flex items-center gap-1">
                <Kbd variant="dark">Esc×2</Kbd>
                <button
                  type="button"
                  onClick={() => void kill()}
                  className="pz-btn flex h-7 w-7 items-center justify-center rounded-[4px] bg-[#FF4F00] text-[#111113] hover:opacity-90"
                  title="Stop execution (Esc x 2)"
                >
                  <IconStop size={14} />
                </button>
              </div>
            ) : (
              <>
                <button
                  type="button"
                  onClick={() => {
                    if (isTauriRuntime()) {
                      void ipc.runUiPreview().catch(() => {});
                    }
                  }}
                  className="pz-btn flex h-7 w-7 items-center justify-center rounded-[4px] text-[#8E8E93] hover:bg-[#1C1C1F] hover:text-[#F4F4F0]"
                  title="Run 12s UI Preview"
                >
                  <IconPlayPreview size={15} />
                </button>
                <button
                  type="button"
                  onClick={() => void openSettings()}
                  className="pz-btn flex h-7 w-7 items-center justify-center rounded-[4px] text-[#8E8E93] hover:bg-[#1C1C1F] hover:text-[#F4F4F0]"
                  title="Open Settings"
                >
                  <IconSettings size={15} />
                </button>
              </>
            )}
          </div>
        </div>

        {/* Ultra-compact single-line monospace caption/status bar when speaking or acting */}
        {showCaptionRow && !showBanner && (
          <div className="pz-animate-enter mt-1 flex items-center justify-between gap-2 border-t border-[#27272A] px-1 pt-1.5 font-mono text-[10px]">
            <span className="truncate text-[#8E8E93]">
              <span className="mr-1.5 text-[#FF4F00]">
                {snapshot.assistant_caption ? 'OUT' : snapshot.user_caption ? 'IN' : 'SYS'}
              </span>
              {captionText || snapshot.status_message}
            </span>
            <span className="shrink-0 text-[#8E8E93]">
              {snapshot.mode === 'guide' ? 'GUIDE' : 'ACT'}
            </span>
          </div>
        )}

        {/* Tier-2 Approval Drawer */}
        {snapshot.state.kind === 'awaiting_approval' && (
          <div className="pz-animate-enter mt-1.5 flex items-center justify-between gap-2 rounded-[4px] border border-[#27272A] border-l-[3px] border-l-[#FF4F00] bg-[#18181B] px-2.5 py-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="h-[6px] w-[6px] shrink-0 bg-[#FF4F00]" />
              <span className="truncate text-[12px] text-[#F4F4F0]">{snapshot.state.reason}</span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                onClick={() =>
                  void reject(
                    snapshot.state.kind === 'awaiting_approval' ? snapshot.state.approval_id : ''
                  )
                }
                className="pz-btn flex items-center gap-1.5 rounded-[4px] border border-[#2E2E32] bg-[#1C1C1F] px-2 py-1 text-[11px] font-medium text-[#F4F4F0] hover:bg-[#27272A]"
              >
                <IconClose size={12} />
                <span>Cancel</span>
                <Kbd variant="dark">Esc</Kbd>
              </button>
              <button
                type="button"
                onClick={() =>
                  void approve(
                    snapshot.state.kind === 'awaiting_approval' ? snapshot.state.approval_id : ''
                  )
                }
                className="pz-btn flex items-center gap-1.5 rounded-[4px] bg-[#FF4F00] px-2 py-1 text-[11px] font-semibold text-[#111113] hover:opacity-90"
              >
                <IconCheck size={12} />
                <span>Approve</span>
                <Kbd variant="accent">Enter</Kbd>
              </button>
            </div>
          </div>
        )}

        {/* Paused by human */}
        {snapshot.state.kind === 'paused_by_human' && (
          <div className="pz-animate-enter mt-1.5 flex items-center justify-between gap-2 rounded-[4px] border border-[#27272A] bg-[#18181B] px-2.5 py-1.5">
            <span className="truncate font-mono text-[11px] text-[#F4F4F0]">
              PAUSED: {snapshot.state.reason}
            </span>
            <button
              type="button"
              onClick={() => void resume()}
              className="pz-btn flex shrink-0 items-center gap-1 rounded-[4px] bg-[#F4F4F0] px-2.5 py-1 text-[11px] font-semibold text-[#111113] hover:opacity-90"
            >
              Resume
            </button>
          </div>
        )}

        {/* Hard kill switch active */}
        {snapshot.state.kind === 'killed' && (
          <div className="pz-animate-enter mt-1.5 flex items-center justify-between gap-2 rounded-[4px] border border-[#27272A] border-l-[3px] border-l-[#FF4F00] bg-[#18181B] px-2.5 py-1.5">
            <span className="font-mono text-[11px] text-[#F4F4F0]">
              HALTED · KILL SWITCH ACTIVE (<Kbd variant="dark">Esc×2</Kbd>)
            </span>
            <button
              type="button"
              onClick={() => void reset()}
              className="pz-btn flex shrink-0 items-center gap-1 rounded-[4px] bg-[#F4F4F0] px-2.5 py-1 text-[11px] font-semibold text-[#111113] hover:opacity-90"
            >
              <IconRefresh size={12} />
              Reset
            </button>
          </div>
        )}

        {/* First-run setup strip */}
        {snapshot.needs_onboarding && snapshot.state.kind === 'idle' && !error && (
          <div className="pz-animate-enter mt-1.5 flex items-center justify-between gap-2 rounded-[4px] border border-[#27272A] bg-[#18181B] px-2.5 py-1.5">
            <span className="truncate font-mono text-[11px] text-[#8E8E93]">
              NO ENGINE CONFIGURED · ADD GEMINI KEY OR SELECT LOCAL MODEL
            </span>
            <button
              type="button"
              onClick={() => void openSettings()}
              className="pz-btn shrink-0 rounded-[4px] bg-[#F4F4F0] px-2.5 py-1 text-[11px] font-semibold text-[#111113] hover:opacity-90"
            >
              Configure Engine
            </button>
          </div>
        )}

        {/* Inline error strip */}
        {error &&
          snapshot.state.kind !== 'killed' &&
          snapshot.state.kind !== 'awaiting_approval' && (
            <div className="pz-animate-enter mt-1.5 truncate rounded-[4px] border border-[#27272A] border-l-[3px] border-l-[#FF4F00] bg-[#18181B] px-2.5 py-1.5 font-mono text-[11px] text-[#F4F4F0]">
              ERROR: {error}
            </div>
          )}
      </div>
    </div>
  );
}
