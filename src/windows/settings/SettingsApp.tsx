import { useEffect, useState } from 'react';
import {
  Activity,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cpu,
  Download,
  ExternalLink,
  KeyRound,
  Keyboard,
  ShieldCheck,
  Sparkles,
  Trash2,
} from 'lucide-react';
import { PilotZeroMark } from '@/components/PilotZeroMark';
import { ipc, isTauriRuntime } from '@/lib/ipc';
import {
  DEFAULT_SETTINGS,
  DEFAULT_SNAPSHOT,
  type AgentSettings,
  type DiscoveredLocalModel,
  type OllamaPullProgress,
  type ProviderKind,
  type SecretStatus,
  type SpeedPreset,
  type UiStateSnapshot,
} from '@/lib/types';

const LOCAL_MODEL_PRESETS = [
  'Holo3-35B-A3B',
  'MAI-UI-8B',
  'qwen3.5:9b',
  'qwen3-vl:8b',
  'gemma4:e2b',
  'phi-4-reasoning-vision:15b',
  'glm-4.6v:9b',
  'qwen2.5-vl:7b',
  'llava:13b',
];

const ONE_CLICK_OLLAMA_MODELS = ['qwen3-vl:8b', 'gemma4:e2b'];
const HOTKEY_OPTIONS = ['Ctrl+Shift+Space', 'Alt+Space', 'Ctrl+Space'];

export function SettingsApp() {
  const [settings, setSettings] = useState<AgentSettings>(DEFAULT_SETTINGS);
  const [snapshot, setSnapshot] = useState<UiStateSnapshot>(DEFAULT_SNAPSHOT);
  const [secrets, setSecrets] = useState<SecretStatus>({
    has_gemini_key: false,
    has_local_key: false,
  });
  const [geminiKeyInput, setGeminiKeyInput] = useState('');
  const [localKeyInput, setLocalKeyInput] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [healthMsg, setHealthMsg] = useState<string | null>(null);
  const [discovered, setDiscovered] = useState<DiscoveredLocalModel[]>([]);
  const [pullProgress, setPullProgress] = useState<OllamaPullProgress | null>(null);
  const [pullError, setPullError] = useState<string | null>(null);
  const [telemetryOpen, setTelemetryOpen] = useState(false);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void ipc.getSettings().then(setSettings).catch(() => {});
    void ipc.getSnapshot().then(setSnapshot).catch(() => {});
    void ipc.getSecretStatus().then(setSecrets).catch(() => {});
    void ipc.discoverLocalModels().then(setDiscovered).catch(() => {});

    let unState = () => {};
    let unPull = () => {};
    void ipc.onStateUpdate(setSnapshot).then((fn) => {
      unState = fn;
    });
    void ipc
      .onOllamaPull((prog) => {
        setPullProgress(prog);
        if (prog.done) {
          void ipc.discoverLocalModels().then(setDiscovered).catch(() => {});
        }
      })
      .then((fn) => {
        unPull = fn;
      });
    return () => {
      unState();
      unPull();
    };
  }, []);

  const flash = (msg: string) => {
    setNotice(msg);
    setTimeout(() => setNotice(null), 2600);
  };

  const saveSettings = async () => {
    if (!isTauriRuntime()) return;
    await ipc.updateSettings(settings);
    flash('Settings saved & applied live');
  };

  const handleSaveGeminiKey = async () => {
    if (!geminiKeyInput.trim() || !isTauriRuntime()) return;
    const status = await ipc.saveSecret('gemini_api_key', geminiKeyInput.trim());
    setSecrets(status);
    setGeminiKeyInput('');
    flash('Gemini key stored securely in OS Keyring');
  };

  const handleDeleteGeminiKey = async () => {
    if (!isTauriRuntime()) return;
    const status = await ipc.deleteSecret('gemini_api_key');
    setSecrets(status);
    flash('Gemini key removed from OS Keyring');
  };

  const handleSaveLocalKey = async () => {
    if (!localKeyInput.trim() || !isTauriRuntime()) return;
    const status = await ipc.saveSecret('local_api_key', localKeyInput.trim());
    setSecrets(status);
    setLocalKeyInput('');
    flash('Local API token stored in OS Keyring');
  };

  const handleHealthCheck = async () => {
    if (!isTauriRuntime()) return;
    setHealthMsg('Checking…');
    try {
      const res = await ipc.checkProviderHealth();
      setHealthMsg(res);
    } catch (e) {
      setHealthMsg(e instanceof Error ? e.message : String(e));
    }
  };

  const handlePullOllama = async (tag: string) => {
    if (!isTauriRuntime()) return;
    setPullError(null);
    setPullProgress({
      model: tag,
      status: 'starting pull…',
      completed: 0,
      total: 0,
      percent: 0,
      done: false,
    });
    try {
      await ipc.pullOllamaModel(tag);
      flash(`Pulled ${tag} via Ollama`);
    } catch (e) {
      setPullError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleHotkeyChange = async (next: string) => {
    setSettings((s) => ({ ...s, global_hotkey: next }));
    if (isTauriRuntime()) {
      await ipc.setGlobalHotkey(next).catch(() => {});
      flash(`Hotkey updated to ${next}`);
    }
  };

  const handleAutostartToggle = async (enabled: boolean) => {
    setSettings((s) => ({ ...s, autostart_enabled: enabled }));
    if (isTauriRuntime()) {
      await ipc.setAutostart(enabled).catch(() => {});
    }
  };

  const handleRecordingModeToggle = async (enabled: boolean) => {
    setSettings((s) => ({ ...s, recording_mode: enabled }));
    if (isTauriRuntime()) {
      await ipc.setRecordingMode(enabled).catch(() => {});
      flash(
        enabled
          ? 'Recording Mode ON — HUD visible in OBS / Snipping Tool'
          : 'Recording Mode OFF — HUD hidden from screen capture'
      );
    }
  };

  const handleRunUiPreview = async () => {
    if (!isTauriRuntime()) return;
    try {
      await ipc.runUiPreview();
      flash('Running 12s UI Preview (Esc × 2 cancels)');
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    }
  };

  const showOnboarding = !secrets.has_gemini_key && !discovered.some((m) => m.is_vision_capable);

  return (
    <div className="mx-auto max-w-[700px] px-6 py-7 text-[#F4F4F0]">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-3">
          <PilotZeroMark size={36} className="shrink-0 rounded-lg border border-[#27272A]" />
          <div>
            <h1 className="text-xl font-semibold tracking-tight text-[#F4F4F0]">Pilot Zero Settings</h1>
            <p className="mt-0.5 text-xs text-zinc-400">
              v1.0.0 · Zero-cost hybrid desktop agent · Ephemeral RAM capture · OS Keyring secrets
            </p>
          </div>
        </div>
        {notice && (
          <div className="flex items-center gap-1.5 rounded-lg bg-emerald-500/15 px-3 py-1.5 text-xs font-medium text-emerald-300">
            <CheckCircle2 className="h-3.5 w-3.5" />
            {notice}
          </div>
        )}
      </div>

      {/* Zero-Friction First-Run Quick Setup Card */}
      {showOnboarding && (
        <section className="mt-5 rounded-2xl border border-cyan-400/35 bg-cyan-950/25 p-4">
          <div className="text-sm font-semibold text-cyan-200">Quick Setup (Choose One Path)</div>
          <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
            <div className="rounded-xl border border-white/10 bg-zinc-950/60 p-3">
              <div className="font-semibold text-zinc-100">Path A · Instant Free Cloud</div>
              <p className="mt-1 text-[11px] text-zinc-400">
                Paste a free Google AI Studio key to start in seconds.
              </p>
              <a
                href="https://aistudio.google.com/apikey"
                target="_blank"
                rel="noreferrer"
                className="mt-1.5 inline-flex items-center gap-1 text-[11px] text-cyan-300 hover:underline"
              >
                Get free Gemini key <ExternalLink className="h-3 w-3" />
              </a>
              <div className="mt-2 flex gap-1.5">
                <input
                  type="password"
                  value={geminiKeyInput}
                  onChange={(e) => setGeminiKeyInput(e.target.value)}
                  placeholder="AIza…"
                  className="min-w-0 flex-1 rounded-lg border border-white/10 bg-zinc-900 px-2 py-1.5 text-[11px] outline-none"
                />
                <button
                  type="button"
                  onClick={() => void handleSaveGeminiKey()}
                  className="rounded-lg bg-cyan-500 px-2.5 py-1.5 text-[11px] font-semibold text-zinc-950"
                >
                  Save
                </button>
              </div>
              <button
                type="button"
                onClick={() => void handleHealthCheck()}
                className="mt-2 w-full rounded-lg border border-white/10 bg-white/5 py-1 text-[11px] hover:bg-white/10"
              >
                Test Connection
              </button>
            </div>
            <div className="rounded-xl border border-white/10 bg-zinc-950/60 p-3">
              <div className="font-semibold text-zinc-100">Path B · 100% Free Offline</div>
              <p className="mt-1 text-[11px] text-zinc-400">
                Pull a recommended local vision model into Ollama with one click.
              </p>
              <div className="mt-2 flex flex-col gap-1.5">
                {ONE_CLICK_OLLAMA_MODELS.map((tag) => (
                  <button
                    key={tag}
                    type="button"
                    onClick={() => void handlePullOllama(tag)}
                    className="flex items-center justify-center gap-1.5 rounded-lg bg-emerald-500/20 px-2.5 py-1.5 text-[11px] font-medium text-emerald-200 hover:bg-emerald-500/30"
                  >
                    <Download className="h-3 w-3" />
                    Install {tag}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </section>
      )}

      {/* Intelligence Provider */}
      <section className="mt-5 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <div className="flex items-center gap-2 text-sm font-medium text-zinc-100">
          <Sparkles className="h-4 w-4 text-cyan-400" />
          Intelligence Provider
        </div>

        <div className="mt-3 grid grid-cols-3 gap-2">
          {(
            [
              ['gemini_helium', 'Gemini Helium', 'Fast planning · Free tier'],
              ['gemini_live', 'Gemini Live', 'Full-duplex voice & video'],
              ['local_open_ai', 'Local OpenAI', '$0 offline VLM server'],
            ] as Array<[ProviderKind, string, string]>
          ).map(([id, title, sub]) => (
            <button
              key={id}
              type="button"
              onClick={() => setSettings((s) => ({ ...s, active_provider: id }))}
              className={`rounded-xl border p-3 text-left transition ${
                settings.active_provider === id
                  ? 'border-cyan-400/60 bg-cyan-500/12'
                  : 'border-white/8 bg-white/[0.02] hover:bg-white/[0.05]'
              }`}
            >
              <div className="text-xs font-semibold">{title}</div>
              <div className="mt-0.5 text-[11px] text-zinc-400">{sub}</div>
            </button>
          ))}
        </div>

        <div className="mt-4 grid grid-cols-2 gap-3 text-xs">
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Gemini Helium Model</span>
            <input
              value={settings.gemini_helium_model}
              onChange={(e) => setSettings((s) => ({ ...s, gemini_helium_model: e.target.value }))}
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 text-zinc-100 outline-none focus:border-cyan-400/60"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Gemini Live Model</span>
            <input
              value={settings.gemini_live_model}
              onChange={(e) => setSettings((s) => ({ ...s, gemini_live_model: e.target.value }))}
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 text-zinc-100 outline-none focus:border-cyan-400/60"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Gemini Thinking Level</span>
            <select
              value={settings.gemini_thinking_level}
              onChange={(e) =>
                setSettings((s) => ({
                  ...s,
                  gemini_thinking_level: e.target.value as 'minimal' | 'low' | 'medium',
                }))
              }
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 text-zinc-100 outline-none focus:border-cyan-400/60"
            >
              <option value="minimal">Minimal (lowest latency)</option>
              <option value="low">Low</option>
              <option value="medium">Medium</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Local OpenAI Endpoint</span>
            <input
              value={settings.local_endpoint_url}
              onChange={(e) => setSettings((s) => ({ ...s, local_endpoint_url: e.target.value }))}
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 text-zinc-100 outline-none focus:border-cyan-400/60"
            />
          </label>
          <label className="col-span-2 flex flex-col gap-1">
            <span className="text-zinc-400">Local VLM Model (2026 ranked presets)</span>
            <input
              list="local-model-presets"
              value={settings.local_model}
              onChange={(e) => setSettings((s) => ({ ...s, local_model: e.target.value }))}
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 text-zinc-100 outline-none focus:border-cyan-400/60"
            />
            <datalist id="local-model-presets">
              {LOCAL_MODEL_PRESETS.map((m) => (
                <option key={m} value={m} />
              ))}
              {discovered.map((m) => (
                <option key={`${m.backend}-${m.model_id}`} value={m.model_id} />
              ))}
            </datalist>
          </label>
        </div>

        {/* One-Click Ollama Pull */}
        <div className="mt-3 flex flex-wrap items-center gap-2 text-xs">
          <span className="text-[11px] text-zinc-400">One-click Ollama pull:</span>
          {ONE_CLICK_OLLAMA_MODELS.map((tag) => (
            <button
              key={tag}
              type="button"
              onClick={() => void handlePullOllama(tag)}
              className="inline-flex items-center gap-1 rounded-lg border border-emerald-400/30 bg-emerald-500/12 px-2.5 py-1 text-[11px] text-emerald-200 hover:bg-emerald-500/25"
            >
              <Download className="h-3 w-3" />
              {tag}
            </button>
          ))}
        </div>

        {pullProgress && (
          <div className="mt-2 rounded-lg border border-white/10 bg-zinc-950/70 p-2 text-[11px]">
            <div className="flex justify-between text-zinc-300">
              <span>
                {pullProgress.model}: {pullProgress.status}
              </span>
              <span>{pullProgress.percent.toFixed(0)}%</span>
            </div>
            <div className="mt-1 h-1.5 w-full overflow-hidden rounded-full bg-white/10">
              <div
                className="h-full rounded-full bg-emerald-400 transition-all"
                style={{ width: `${pullProgress.percent}%` }}
              />
            </div>
          </div>
        )}
        {pullError && <div className="mt-2 text-[11px] text-rose-300">{pullError}</div>}

        {discovered.length > 0 && (
          <div className="mt-3 rounded-xl border border-emerald-400/25 bg-emerald-500/8 p-2.5">
            <div className="text-[11px] font-medium text-emerald-300">
              Auto-discovered local models (ranked by GUI capability)
            </div>
            <div className="mt-1.5 flex flex-wrap gap-1.5">
              {discovered.map((m) => (
                <button
                  key={`${m.backend}-${m.model_id}`}
                  type="button"
                  onClick={() =>
                    setSettings((s) => ({
                      ...s,
                      active_provider: 'local_open_ai',
                      local_endpoint_url: m.endpoint_url,
                      local_model: m.model_id,
                    }))
                  }
                  className="rounded-lg border border-white/10 bg-zinc-950/70 px-2 py-1 text-[10px] text-zinc-200 hover:border-emerald-400/50"
                >
                  {m.model_id} ({m.backend}
                  {m.is_vision_capable ? ' · vision' : ''})
                </button>
              ))}
            </div>
          </div>
        )}

        <div className="mt-3 flex items-center justify-between gap-3">
          <button
            type="button"
            onClick={() => void handleHealthCheck()}
            className="rounded-lg border border-white/12 bg-white/5 px-3 py-1.5 text-xs font-medium hover:bg-white/10"
          >
            Test Connection
          </button>
          {healthMsg && <span className="truncate text-[11px] text-zinc-300">{healthMsg}</span>}
        </div>
      </section>

      {/* Global Hotkey & Startup */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <div className="flex items-center gap-2 text-sm font-medium text-zinc-100">
          <Keyboard className="h-4 w-4 text-violet-400" />
          Global Shortcut &amp; Startup
        </div>
        <div className="mt-3 grid grid-cols-3 gap-2">
          {HOTKEY_OPTIONS.map((hk) => (
            <button
              key={hk}
              type="button"
              onClick={() => void handleHotkeyChange(hk)}
              className={`rounded-xl border px-3 py-2 text-xs font-medium transition ${
                settings.global_hotkey === hk
                  ? 'border-violet-400/60 bg-violet-500/15 text-violet-200'
                  : 'border-white/8 bg-white/[0.02] text-zinc-300 hover:bg-white/[0.05]'
              }`}
            >
              {hk}
            </button>
          ))}
        </div>
        <label className="mt-3 flex items-center justify-between text-xs">
          <span className="text-zinc-300">Launch Pilot Zero on Windows startup</span>
          <input
            type="checkbox"
            checked={settings.autostart_enabled}
            onChange={(e) => void handleAutostartToggle(e.target.checked)}
          />
        </label>
        <div className="mt-3 border-t border-white/8 pt-3">
          <label className="flex items-center justify-between gap-3 text-xs">
            <span className="text-zinc-300">
              Recording Mode (Show HUD in Screen Capture)
              <span className="block text-[11px] text-zinc-500">
                Uses <code className="text-zinc-400">WDA_NONE</code> so OBS Studio &amp; Snipping Tool record rings, arrows, and amber safety gates.
              </span>
            </span>
            <input
              type="checkbox"
              checked={settings.recording_mode}
              onChange={(e) => void handleRecordingModeToggle(e.target.checked)}
            />
          </label>
          <div className="mt-3 flex items-center justify-between gap-3">
            <span className="text-[11px] text-zinc-400">
              Test all live overlays, captions &amp; Safety Gate without an API key.
            </span>
            <button
              type="button"
              onClick={() => void handleRunUiPreview()}
              className="flex shrink-0 items-center gap-1.5 rounded-lg border border-[#FF4F00]/45 bg-[#FF4F00]/15 px-3 py-1.5 text-xs font-medium text-[#F4F4F0] hover:bg-[#FF4F00]/25"
            >
              <Sparkles className="h-3.5 w-3.5" />
              Run 12s UI Preview
            </button>
          </div>
        </div>
      </section>

      {/* OS Keyring Vault */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <div className="flex items-center gap-2 text-sm font-medium text-zinc-100">
          <KeyRound className="h-4 w-4 text-amber-400" />
          API Key Vault (OS Native Keyring)
        </div>
        <div className="mt-3 space-y-2.5 text-xs">
          <div className="flex items-center gap-2">
            <input
              type="password"
              value={geminiKeyInput}
              onChange={(e) => setGeminiKeyInput(e.target.value)}
              placeholder={
                secrets.has_gemini_key ? '•••••••• (stored in Keyring)' : 'Enter Gemini API key'
              }
              className="flex-1 rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 outline-none focus:border-cyan-400/60"
            />
            <button
              type="button"
              onClick={() => void handleSaveGeminiKey()}
              className="rounded-lg bg-cyan-500/25 px-3 py-2 font-medium text-cyan-200 hover:bg-cyan-500/35"
            >
              Save
            </button>
            {secrets.has_gemini_key && (
              <button
                type="button"
                onClick={() => void handleDeleteGeminiKey()}
                className="rounded-lg bg-rose-500/20 p-2 text-rose-300 hover:bg-rose-500/30"
                title="Delete stored key"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
          <div className="flex items-center gap-2">
            <input
              type="password"
              value={localKeyInput}
              onChange={(e) => setLocalKeyInput(e.target.value)}
              placeholder={
                secrets.has_local_key
                  ? '•••••••• (stored in Keyring)'
                  : 'Optional local server bearer token'
              }
              className="flex-1 rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 outline-none focus:border-cyan-400/60"
            />
            <button
              type="button"
              onClick={() => void handleSaveLocalKey()}
              className="rounded-lg bg-white/10 px-3 py-2 font-medium text-zinc-200 hover:bg-white/20"
            >
              Save
            </button>
          </div>
        </div>
      </section>

      {/* Speed Presets & Hybrid Routing */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <div className="flex items-center gap-2 text-sm font-medium text-zinc-100">
          <Cpu className="h-4 w-4 text-emerald-400" />
          Speed Preset &amp; Hybrid Cascade
        </div>
        <div className="mt-3 grid grid-cols-3 gap-2">
          {(
            [
              ['deliberate', 'Deliberate', '450ms settle · max accuracy'],
              ['balanced', 'Balanced', '160ms settle · speculative'],
              ['fast', 'Fast', '45ms settle · lowest latency'],
            ] as Array<[SpeedPreset, string, string]>
          ).map(([id, label, desc]) => (
            <button
              key={id}
              type="button"
              onClick={() => setSettings((s) => ({ ...s, speed_preset: id }))}
              className={`rounded-xl border p-2.5 text-left transition ${
                settings.speed_preset === id
                  ? 'border-emerald-400/60 bg-emerald-500/12'
                  : 'border-white/8 bg-white/[0.02] hover:bg-white/[0.05]'
              }`}
            >
              <div className="text-xs font-semibold">{label}</div>
              <div className="mt-0.5 text-[10px] text-zinc-400">{desc}</div>
            </button>
          ))}
        </div>

        <div className="mt-3 space-y-2 text-xs">
          <label className="flex items-center justify-between">
            <span className="text-zinc-300">Enable A11y Tree Fast-Path (&lt;15ms deterministic)</span>
            <input
              type="checkbox"
              checked={settings.enable_a11y_fast_path}
              onChange={(e) =>
                setSettings((s) => ({ ...s, enable_a11y_fast_path: e.target.checked }))
              }
            />
          </label>
          <label className="flex items-center justify-between">
            <span className="text-zinc-300">Enable Debug Trace (writes screenshots to disk)</span>
            <input
              type="checkbox"
              checked={settings.debug_trace_enabled}
              onChange={(e) =>
                setSettings((s) => ({ ...s, debug_trace_enabled: e.target.checked }))
              }
            />
          </label>
        </div>
      </section>

      {/* Safety Controls */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <div className="flex items-center gap-2 text-sm font-medium text-zinc-100">
          <ShieldCheck className="h-4 w-4 text-amber-400" />
          Human Safety Gate
        </div>
        <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
          <label className="col-span-2 flex items-center justify-between">
            <span className="text-zinc-300">
              Require amber approval for passwords, payments, send, sudo/rm, registry edits
            </span>
            <input
              type="checkbox"
              checked={settings.enable_safety_gate}
              onChange={(e) => setSettings((s) => ({ ...s, enable_safety_gate: e.target.checked }))}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Mouse preemption threshold (px)</span>
            <input
              type="number"
              min={5}
              max={200}
              value={settings.human_preemption_distance_px}
              onChange={(e) =>
                setSettings((s) => ({
                  ...s,
                  human_preemption_distance_px: Number(e.target.value) || 15,
                }))
              }
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 outline-none"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-zinc-400">Esc × 2 kill-switch window (ms)</span>
            <input
              type="number"
              min={250}
              max={3000}
              value={settings.kill_switch_double_esc_ms}
              onChange={(e) =>
                setSettings((s) => ({
                  ...s,
                  kill_switch_double_esc_ms: Number(e.target.value) || 1000,
                }))
              }
              className="rounded-lg border border-white/10 bg-zinc-950 px-2.5 py-2 outline-none"
            />
          </label>
        </div>
      </section>

      {/* Collapsible Live Telemetry Panel */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <button
          type="button"
          onClick={() => setTelemetryOpen((v) => !v)}
          className="flex w-full items-center justify-between text-sm font-medium text-zinc-100"
        >
          <span className="flex items-center gap-2">
            <Activity className="h-4 w-4 text-cyan-400" />
            Live Telemetry
          </span>
          {telemetryOpen ? (
            <ChevronDown className="h-4 w-4 text-zinc-400" />
          ) : (
            <ChevronRight className="h-4 w-4 text-zinc-400" />
          )}
        </button>
        {telemetryOpen && (
          <div className="mt-3 grid grid-cols-4 gap-2 text-xs">
            {(
              [
                ['Capture', `${snapshot.telemetry.capture_ms}ms`],
                ['A11y', `${snapshot.telemetry.a11y_ms}ms`],
                ['Model TTFT', `${snapshot.telemetry.model_ttft_ms}ms`],
                ['Action', `${snapshot.telemetry.action_ms}ms`],
                ['A11y Hits', `${snapshot.telemetry.a11y_fast_path_hits}`],
                ['VLM Fallbacks', `${snapshot.telemetry.vision_fallbacks}`],
                ['Stuck Recoveries', `${snapshot.telemetry.stuck_recoveries}`],
                ['Static Dropped', `${snapshot.frames_dropped_static}`],
              ] as Array<[string, string]>
            ).map(([k, v]) => (
              <div key={k} className="rounded-xl border border-white/8 bg-zinc-950/70 p-2">
                <div className="text-[10px] text-zinc-400">{k}</div>
                <div className="mt-0.5 font-mono text-xs font-semibold text-zinc-100">{v}</div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Custom Instructions */}
      <section className="mt-4 rounded-2xl border border-white/10 bg-zinc-900/60 p-4">
        <label className="flex flex-col gap-2 text-xs">
          <span className="text-sm font-medium text-zinc-100">Custom Instructions</span>
          <textarea
            rows={3}
            value={settings.custom_instructions}
            onChange={(e) => setSettings((s) => ({ ...s, custom_instructions: e.target.value }))}
            placeholder="Optional persistent preferences (e.g., always prefer keyboard shortcuts, keep callouts terse)."
            className="rounded-lg border border-white/10 bg-zinc-950 p-2.5 text-zinc-100 outline-none focus:border-cyan-400/60"
          />
        </label>
      </section>

      <div className="mt-5 flex justify-end">
        <button
          type="button"
          onClick={() => void saveSettings()}
          className="rounded-xl bg-cyan-500 px-5 py-2 text-xs font-semibold text-zinc-950 transition hover:bg-cyan-400"
        >
          Save Settings
        </button>
      </div>
    </div>
  );
}
