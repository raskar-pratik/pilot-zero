import { useEffect, useState, type FormEvent } from 'react';
import {
  Compass,
  Mic,
  MicOff,
  Play,
  RotateCcw,
  Send,
  Settings,
  ShieldAlert,
  Sparkles,
  Square,
  Zap,
} from 'lucide-react';
import { PilotZeroMark } from '@/components/PilotZeroMark';
import { ipc, isTauriRuntime } from '@/lib/ipc';
import { usePilotZeroStore } from '@/lib/store';
import type { ProviderKind } from '@/lib/types';

const PROVIDER_LABELS: Record<ProviderKind, string> = {
  gemini_live: 'Live',
  gemini_helium: 'Helium',
  local_open_ai: 'Local',
};

const PROVIDER_ORDER: ProviderKind[] = ['gemini_helium', 'gemini_live', 'local_open_ai'];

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

  const showBanner =
    snapshot.state.kind === 'awaiting_approval' ||
    snapshot.state.kind === 'paused_by_human' ||
    snapshot.state.kind === 'killed' ||
    snapshot.needs_onboarding ||
    Boolean(error);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void ipc.resizeCommandPill(620, showBanner ? 132 : 76).catch(() => {});
  }, [showBanner]);

  // One-click Voice / Mute toggle driven strictly by native Rust WASAPI audio engine.
  // Zero raw audio crosses WebView IPC; UI receives throttled <=20Hz `mic_level` floats.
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

  const isBusy =
    snapshot.state.kind === 'thinking' ||
    snapshot.state.kind === 'acting' ||
    snapshot.state.kind === 'listening';

  const statusColor =
    snapshot.state.kind === 'killed'
      ? 'bg-rose-500 shadow-[0_0_10px_rgba(244,63,94,0.8)]'
      : snapshot.state.kind === 'awaiting_approval'
        ? 'bg-amber-400 shadow-[0_0_10px_rgba(251,191,36,0.8)]'
        : snapshot.state.kind === 'paused_by_human'
          ? 'bg-orange-400'
          : snapshot.mode === 'guide'
            ? 'bg-violet-400 shadow-[0_0_10px_rgba(167,139,250,0.8)]'
            : isBusy
              ? 'bg-emerald-400 animate-pulse shadow-[0_0_10px_rgba(52,211,153,0.85)]'
              : 'bg-cyan-400/80';

  const micPercent = Math.min(100, Math.round(snapshot.mic_level * 220));
  const captionText = snapshot.assistant_caption
    ? `Pilot Zero: ${snapshot.assistant_caption}`
    : snapshot.user_caption
      ? `You: ${snapshot.user_caption}`
      : '';

  return (
    <div className="flex h-full w-full flex-col items-center justify-start px-2 pt-2 select-none">
      <div className="glass-pill flex w-full max-w-[604px] flex-col rounded-2xl px-2.5 py-2 transition-all">
        <div className="flex items-center gap-2">
          {/* Draggable handle + Swiss mark + live status LED + optional REC badge */}
          <div
            data-tauri-drag-region
            className="flex cursor-grab items-center gap-1.5 pl-0.5 pr-0.5 active:cursor-grabbing"
            title={snapshot.status_message}
          >
            <PilotZeroMark size={20} className="shrink-0" />
            <span className={`h-2 w-2 rounded-full ${statusColor}`} />
            {snapshot.recording_mode && (
              <span
                className="rounded border border-[#FF4F00]/60 bg-[#FF4F00]/20 px-1 py-0.5 text-[9px] font-bold tracking-wider text-[#F4F4F0]"
                title="Recording Mode active: HUD visible to OBS / Snipping Tool"
              >
                REC
              </span>
            )}
          </div>

          {/* Act / Guide toggle */}
          <div className="flex items-center rounded-xl bg-white/[0.06] p-0.5">
            <button
              type="button"
              onClick={() => void switchMode('act')}
              className={`flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium transition ${
                snapshot.mode === 'act'
                  ? 'bg-cyan-500/25 text-cyan-200 shadow-inner'
                  : 'text-zinc-400 hover:text-zinc-200'
              }`}
            >
              <Zap className="h-3 w-3" />
              Act
            </button>
            <button
              type="button"
              onClick={() => void switchMode('guide')}
              className={`flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium transition ${
                snapshot.mode === 'guide'
                  ? 'bg-violet-500/25 text-violet-200 shadow-inner'
                  : 'text-zinc-400 hover:text-zinc-200'
              }`}
            >
              <Compass className="h-3 w-3" />
              Guide
            </button>
          </div>

          {/* Seamless text / voice input + compact inline live caption placeholder */}
          <form onSubmit={(e) => void handleSubmit(e)} className="flex min-w-0 flex-1 items-center gap-1.5">
            <input
              type="text"
              value={input}
              onChange={(e) => setInput(e.target.value)}
              placeholder={
                captionText
                  ? captionText
                  : snapshot.modality === 'voice'
                    ? snapshot.mic_muted
                      ? 'Mic muted · type or unmute'
                      : 'Listening live via WASAPI…'
                    : snapshot.mode === 'guide'
                      ? 'Ask Pilot Zero to point something out…'
                      : 'Tell Pilot Zero what to do…'
              }
              className="h-9 min-w-0 flex-1 truncate bg-transparent px-1.5 text-[13px] text-zinc-100 placeholder-zinc-400 outline-none"
              autoFocus
            />
            {input.trim().length > 0 && (
              <button
                type="submit"
                className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-cyan-500/25 text-cyan-200 transition hover:bg-cyan-500/40"
                title="Send instruction"
              >
                <Send className="h-3.5 w-3.5" />
              </button>
            )}
          </form>

          {/* Compact live Mic Activity bar (<= 20Hz float updates, zero height bloat) */}
          {snapshot.modality === 'voice' && (
            <div
              className="flex h-5 w-8 shrink-0 items-center justify-center gap-0.5 rounded-md bg-white/[0.04] px-1"
              title={`Mic activity ${micPercent}%`}
            >
              {[0.35, 0.7, 1.0, 0.55].map((weight, idx) => {
                const h = snapshot.mic_muted
                  ? 2
                  : Math.max(3, Math.round((micPercent / 100) * 14 * weight));
                return (
                  <span
                    key={idx}
                    className={`w-1 rounded-full transition-all duration-75 ${
                      snapshot.mic_muted ? 'bg-zinc-600' : 'bg-emerald-400'
                    }`}
                    style={{ height: `${h}px` }}
                  />
                );
              })}
            </div>
          )}

          {/* One-click Mic / Mute toggle */}
          <button
            type="button"
            onClick={() => void toggleVoiceOrMute()}
            className={`relative flex h-8 w-8 shrink-0 items-center justify-center rounded-xl transition ${
              snapshot.modality === 'voice' && !snapshot.mic_muted
                ? 'bg-emerald-500/25 text-emerald-300 ring-1 ring-emerald-400/50'
                : snapshot.modality === 'voice' && snapshot.mic_muted
                  ? 'bg-rose-500/20 text-rose-300 ring-1 ring-rose-400/40'
                  : 'bg-white/[0.05] text-zinc-300 hover:bg-white/[0.12]'
            }`}
            title={
              snapshot.modality !== 'voice'
                ? 'Enable Voice (WASAPI full-duplex)'
                : snapshot.mic_muted
                  ? 'Unmute microphone'
                  : 'Mute microphone'
            }
          >
            {snapshot.modality === 'voice' && snapshot.mic_muted ? (
              <MicOff className="h-3.5 w-3.5" />
            ) : (
              <Mic className="h-3.5 w-3.5" />
            )}
          </button>

          {/* Provider switcher badge */}
          <button
            type="button"
            onClick={cycleProvider}
            className="flex h-8 shrink-0 items-center gap-1 rounded-xl bg-white/[0.06] px-2.5 text-[11px] font-medium text-zinc-200 transition hover:bg-white/[0.12]"
            title="Switch provider (Helium / Live / Local)"
          >
            <span>{PROVIDER_LABELS[snapshot.provider]}</span>
            {snapshot.last_latency_ms > 0 && (
              <span className="text-[10px] text-zinc-400">{snapshot.last_latency_ms}ms</span>
            )}
          </button>

          {/* Stop / Kill or Preview + Settings buttons */}
          {isBusy ? (
            <button
              type="button"
              onClick={() => void kill()}
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-rose-500/20 text-rose-300 transition hover:bg-rose-500/35"
              title="Stop immediately (Esc × 2)"
            >
              <Square className="h-3 w-3 fill-current" />
            </button>
          ) : (
            <div className="flex shrink-0 items-center gap-1">
              <button
                type="button"
                onClick={() => {
                  if (isTauriRuntime()) {
                    void ipc.runUiPreview().catch(() => {});
                  }
                }}
                className="flex h-8 w-8 items-center justify-center rounded-xl bg-white/[0.05] text-cyan-300/90 transition hover:bg-cyan-500/20 hover:text-cyan-100"
                title="Preview HUD (12s interactive UI showcase)"
              >
                <Sparkles className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => void openSettings()}
                className="flex h-8 w-8 items-center justify-center rounded-xl bg-white/[0.05] text-zinc-400 transition hover:bg-white/[0.12] hover:text-zinc-100"
                title="Settings"
              >
                <Settings className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
        </div>

        {/* Contextual Safety / Pause / Kill / Error drawer */}
        {snapshot.state.kind === 'awaiting_approval' && (
          <div className="mt-2 flex items-center justify-between gap-2 rounded-xl border border-amber-400/35 bg-amber-500/12 px-3 py-2 text-[12px]">
            <div className="flex min-w-0 items-center gap-2 text-amber-200">
              <ShieldAlert className="h-4 w-4 shrink-0 text-amber-400" />
              <span className="truncate">{snapshot.state.reason}</span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                onClick={() =>
                  void reject(
                    snapshot.state.kind === 'awaiting_approval' ? snapshot.state.approval_id : ''
                  )
                }
                className="rounded-lg bg-white/10 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-white/20"
              >
                Cancel (Esc)
              </button>
              <button
                type="button"
                onClick={() =>
                  void approve(
                    snapshot.state.kind === 'awaiting_approval' ? snapshot.state.approval_id : ''
                  )
                }
                className="rounded-lg bg-amber-400 px-2.5 py-1 text-[11px] font-semibold text-zinc-950 hover:bg-amber-300"
              >
                Approve (Enter)
              </button>
            </div>
          </div>
        )}

        {snapshot.state.kind === 'paused_by_human' && (
          <div className="mt-2 flex items-center justify-between gap-2 rounded-xl border border-orange-400/30 bg-orange-500/10 px-3 py-1.5 text-[12px]">
            <span className="truncate text-orange-200">{snapshot.state.reason}</span>
            <button
              type="button"
              onClick={() => void resume()}
              className="flex items-center gap-1 rounded-lg bg-orange-400/25 px-2.5 py-1 text-[11px] font-medium text-orange-100 hover:bg-orange-400/40"
            >
              <Play className="h-3 w-3" />
              Resume
            </button>
          </div>
        )}

        {snapshot.state.kind === 'killed' && (
          <div className="mt-2 flex items-center justify-between gap-2 rounded-xl border border-rose-500/40 bg-rose-500/15 px-3 py-1.5 text-[12px]">
            <span className="text-rose-200">Hard kill switch active (Esc × 2)</span>
            <button
              type="button"
              onClick={() => void reset()}
              className="flex items-center gap-1 rounded-lg bg-rose-500/30 px-2.5 py-1 text-[11px] font-medium text-rose-100 hover:bg-rose-500/45"
            >
              <RotateCcw className="h-3 w-3" />
              Reset
            </button>
          </div>
        )}

        {snapshot.needs_onboarding &&
          snapshot.state.kind === 'idle' &&
          !error && (
            <div className="mt-2 flex items-center justify-between gap-2 rounded-xl border border-cyan-400/30 bg-cyan-500/10 px-3 py-1.5 text-[11px]">
              <span className="truncate text-cyan-100">
                Quick Setup: add a free Gemini key or pick a local vision model
              </span>
              <button
                type="button"
                onClick={() => void openSettings()}
                className="shrink-0 rounded-lg bg-cyan-400/25 px-2.5 py-1 font-medium text-cyan-100 hover:bg-cyan-400/40"
              >
                Open Setup
              </button>
            </div>
          )}

        {error &&
          snapshot.state.kind !== 'killed' &&
          snapshot.state.kind !== 'awaiting_approval' && (
            <div className="mt-2 truncate rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-1.5 text-[11px] text-rose-200">
              {error}
            </div>
          )}
      </div>
    </div>
  );
}
