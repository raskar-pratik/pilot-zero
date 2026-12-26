import { useEffect, useState } from 'react';
import {
  IconCheck,
  IconChevron,
  IconDownload,
  IconExternal,
  IconPlayPreview,
  IconRefresh,
  IconShield,
  IconTrash,
} from '@/components/Icons';
import { Kbd } from '@/components/Kbd';
import { PilotZeroMark } from '@/components/PilotZeroMark';
import { Switch } from '@/components/Switch';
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
const THINKING_LEVELS: Array<['minimal' | 'low' | 'medium', string]> = [
  ['minimal', 'Minimal'],
  ['low', 'Low'],
  ['medium', 'Medium'],
];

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
  const [advancedOpen, setAdvancedOpen] = useState(false);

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
    flash('Settings saved');
  };

  const handleSaveGeminiKey = async () => {
    if (!geminiKeyInput.trim() || !isTauriRuntime()) return;
    const status = await ipc.saveSecret('gemini_api_key', geminiKeyInput.trim());
    setSecrets(status);
    setGeminiKeyInput('');
    flash('Gemini key saved to OS Keyring');
  };

  const handleDeleteGeminiKey = async () => {
    if (!isTauriRuntime()) return;
    const status = await ipc.deleteSecret('gemini_api_key');
    setSecrets(status);
    flash('Gemini key deleted from OS Keyring');
  };

  const handleSaveLocalKey = async () => {
    if (!localKeyInput.trim() || !isTauriRuntime()) return;
    const status = await ipc.saveSecret('local_api_key', localKeyInput.trim());
    setSecrets(status);
    setLocalKeyInput('');
    flash('Local bearer token saved to OS Keyring');
  };

  const handleHealthCheck = async () => {
    if (!isTauriRuntime()) return;
    setHealthMsg('Checking endpoint...');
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
      status: 'starting',
      completed: 0,
      total: 0,
      percent: 0,
      done: false,
    });
    try {
      await ipc.pullOllamaModel(tag);
      flash(`Pulled ${tag}`);
    } catch (e) {
      setPullError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleHotkeyChange = async (next: string) => {
    setSettings((s) => ({ ...s, global_hotkey: next }));
    if (isTauriRuntime()) {
      await ipc.setGlobalHotkey(next).catch(() => {});
      flash(`Hotkey set to ${next}`);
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
      flash(enabled ? 'Recording Mode enabled' : 'Recording Mode disabled');
    }
  };

  const handleRunUiPreview = async () => {
    if (!isTauriRuntime()) return;
    try {
      await ipc.runUiPreview();
      flash('Running 12s UI Preview');
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    }
  };

  const isConnected = secrets.has_gemini_key || discovered.some((m) => m.is_vision_capable);
  const a11yTotal =
    snapshot.telemetry.a11y_fast_path_hits + snapshot.telemetry.vision_fallbacks;
  const a11yPct =
    a11yTotal > 0
      ? `${Math.round((snapshot.telemetry.a11y_fast_path_hits / a11yTotal) * 100)}%`
      : '0%';

  return (
    <div className="mx-auto max-w-[760px] px-6 py-6 text-[#111113]">
      {/* Top Header Bar */}
      <header className="flex items-center justify-between gap-4 border-b border-[#DFDDD5] pb-4">
        <div className="flex items-center gap-3">
          <PilotZeroMark size={32} className="shrink-0" />
          <div>
            <div className="flex items-center gap-2">
              <h1 className="text-[20px] font-bold leading-[1.1] tracking-[-0.03em] text-[#111113]">
                Pilot Zero
              </h1>
              <span className="rounded-[4px] border border-[#DFDDD5] bg-[#FFFFFF] px-1.5 py-[1px] font-mono text-[10px] font-medium text-[#52525A]">
                v1.0.1
              </span>
            </div>
            <p className="mt-0.5 text-[12px] text-[#787774]">
              Local control console · RAM-only capture · OS Keyring secrets
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {notice && (
            <span className="flex items-center gap-1 rounded-[4px] bg-[#E1F3FE] px-2 py-1 font-mono text-[10px] font-medium text-[#1F6C9F]">
              <IconCheck size={12} />
              {notice}
            </span>
          )}
          <span
            className={`rounded-[4px] px-2 py-1 font-mono text-[10px] font-semibold uppercase tracking-wider ${
              isConnected
                ? 'bg-[#EDF3EC] text-[#346538]'
                : 'bg-[#FBF3DB] text-[#956400]'
            }`}
          >
            {isConnected ? 'Ready' : 'Setup Required'}
          </span>
        </div>
      </header>

      {/* Flat Bento Grid */}
      <div className="mt-4 flex flex-col gap-4">
        {/* Card 1: Intelligence Engine (2-Column Split) */}
        <section className="rounded-[8px] border border-[#DFDDD5] bg-[#FFFFFF] p-5">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[#DFDDD5] pb-3">
            <div>
              <h2 className="text-[14px] font-semibold leading-[1.1] tracking-[-0.02em] text-[#111113]">
                Intelligence Engine
              </h2>
              <p className="mt-1 text-[11px] text-[#787774]">
                Select active provider or configure both cloud and offline paths.
              </p>
            </div>
            <div className="flex items-center rounded-[4px] border border-[#DFDDD5] bg-[#F3F2EE] p-[2px]">
              {(
                [
                  ['gemini_helium', 'Helium'],
                  ['gemini_live', 'Live'],
                  ['local_open_ai', 'Local'],
                ] as Array<[ProviderKind, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  onClick={() => setSettings((s) => ({ ...s, active_provider: id }))}
                  className={`pz-btn rounded-[2px] px-2.5 py-1 font-mono text-[10px] font-semibold uppercase tracking-wider ${
                    settings.active_provider === id
                      ? 'bg-[#111113] text-[#F4F4F0]'
                      : 'text-[#52525A] hover:text-[#111113]'
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="mt-4 grid grid-cols-1 gap-5 md:grid-cols-2">
            {/* Left column: Google AI Studio (Free Tier) */}
            <div className="flex flex-col gap-3 md:border-r md:border-[#DFDDD5] md:pr-5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[12px] font-semibold text-[#111113]">
                  Google AI Studio (Free Tier)
                </span>
                <a
                  href="https://aistudio.google.com/apikey"
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex items-center gap-1 font-mono text-[10px] text-[#52525A] underline hover:text-[#111113]"
                >
                  Get key <IconExternal size={11} />
                </a>
              </div>

              <div className="flex items-center gap-1.5">
                <input
                  type="password"
                  value={geminiKeyInput}
                  onChange={(e) => setGeminiKeyInput(e.target.value)}
                  placeholder={
                    secrets.has_gemini_key ? 'Stored in OS Keyring' : 'Paste AI Studio API key'
                  }
                  className="min-w-0 flex-1 rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] text-[#111113] placeholder-[#787774] outline-none focus:border-[#FF4F00]"
                />
                {secrets.has_gemini_key && (
                  <button
                    type="button"
                    onClick={() => void handleDeleteGeminiKey()}
                    className="pz-btn flex h-[30px] w-[30px] shrink-0 items-center justify-center rounded-[4px] border border-[#DFDDD5] bg-[#FDEBEC] text-[#9F2F2D] hover:opacity-85"
                    title="Delete key from OS Keyring"
                  >
                    <IconTrash size={14} />
                  </button>
                )}
              </div>

              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => void handleSaveGeminiKey()}
                  className="pz-btn rounded-[4px] bg-[#111113] px-3 py-1.5 text-[11px] font-semibold text-[#F4F4F0] hover:opacity-90"
                >
                  Save to Keyring
                </button>
                <button
                  type="button"
                  onClick={() => void handleHealthCheck()}
                  className="pz-btn rounded-[4px] border border-[#DFDDD5] bg-[#FFFFFF] px-3 py-1.5 text-[11px] font-medium text-[#111113] hover:bg-[#F3F2EE]"
                >
                  Test Connection
                </button>
              </div>
              {healthMsg && (
                <div className="truncate rounded-[4px] bg-[#F3F2EE] px-2 py-1 font-mono text-[10px] text-[#52525A]">
                  {healthMsg}
                </div>
              )}

              <div className="pt-1">
                <span className="block font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  Thinking Level
                </span>
                <div className="mt-1.5 grid grid-cols-3 rounded-[4px] border border-[#DFDDD5] bg-[#F3F2EE] p-[2px]">
                  {THINKING_LEVELS.map(([val, label]) => (
                    <button
                      key={val}
                      type="button"
                      onClick={() =>
                        setSettings((s) => ({ ...s, gemini_thinking_level: val }))
                      }
                      className={`pz-btn rounded-[2px] py-1 font-mono text-[10px] font-medium ${
                        settings.gemini_thinking_level === val
                          ? 'bg-[#FFFFFF] text-[#111113] border border-[#DFDDD5]'
                          : 'text-[#52525A] hover:text-[#111113]'
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2 pt-1">
                <label className="flex flex-col gap-1">
                  <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                    Helium ID
                  </span>
                  <input
                    value={settings.gemini_helium_model}
                    onChange={(e) =>
                      setSettings((s) => ({ ...s, gemini_helium_model: e.target.value }))
                    }
                    className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2 py-1 font-mono text-[10px] text-[#111113] outline-none focus:border-[#FF4F00]"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                    Live ID
                  </span>
                  <input
                    value={settings.gemini_live_model}
                    onChange={(e) =>
                      setSettings((s) => ({ ...s, gemini_live_model: e.target.value }))
                    }
                    className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2 py-1 font-mono text-[10px] text-[#111113] outline-none focus:border-[#FF4F00]"
                  />
                </label>
              </div>
            </div>

            {/* Right column: 100% Offline Local Engine */}
            <div className="flex flex-col gap-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[12px] font-semibold text-[#111113]">
                  100% Offline Local Engine
                </span>
                <span className="rounded-[4px] bg-[#E1F3FE] px-1.5 py-[2px] font-mono text-[10px] font-medium text-[#1F6C9F]">
                  Ollama / llama.cpp
                </span>
              </div>

              <label className="flex flex-col gap-1">
                <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  Endpoint URL
                </span>
                <input
                  value={settings.local_endpoint_url}
                  onChange={(e) =>
                    setSettings((s) => ({ ...s, local_endpoint_url: e.target.value }))
                  }
                  className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] text-[#111113] outline-none focus:border-[#FF4F00]"
                />
              </label>

              <label className="flex flex-col gap-1">
                <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  Active Model
                </span>
                <input
                  list="local-model-presets"
                  value={settings.local_model}
                  onChange={(e) => setSettings((s) => ({ ...s, local_model: e.target.value }))}
                  className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] text-[#111113] outline-none focus:border-[#FF4F00]"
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

              {/* One-click Ollama pulls */}
              <div className="flex flex-col gap-1.5">
                <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  One-Click Ollama Pull
                </span>
                <div className="flex flex-wrap gap-1.5">
                  {ONE_CLICK_OLLAMA_MODELS.map((tag) => (
                    <button
                      key={tag}
                      type="button"
                      onClick={() => void handlePullOllama(tag)}
                      className="pz-btn inline-flex items-center gap-1 rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1 font-mono text-[10px] font-medium text-[#111113] hover:bg-[#F3F2EE]"
                    >
                      <IconDownload size={12} />
                      Pull {tag}
                    </button>
                  ))}
                </div>
              </div>

              {pullProgress && (
                <div className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] p-2">
                  <div className="flex justify-between font-mono text-[10px] text-[#52525A]">
                    <span className="truncate">
                      {pullProgress.model}: {pullProgress.status}
                    </span>
                    <span className="shrink-0">{pullProgress.percent.toFixed(0)}%</span>
                  </div>
                  <div className="mt-1.5 h-[2px] w-full bg-[#DFDDD5]">
                    <div
                      className="h-full bg-[#FF4F00] transition-all duration-150"
                      style={{ width: `${pullProgress.percent}%` }}
                    />
                  </div>
                </div>
              )}
              {pullError && (
                <div className="rounded-[4px] bg-[#FDEBEC] px-2 py-1 font-mono text-[10px] text-[#9F2F2D]">
                  {pullError}
                </div>
              )}

              {/* Discovered ranked models */}
              {discovered.length > 0 && (
                <div className="flex flex-col gap-1 border-t border-[#DFDDD5] pt-2">
                  <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                    Detected Models (Ranked)
                  </span>
                  <div className="flex flex-col gap-1">
                    {discovered.slice(0, 4).map((m) => {
                      const active =
                        settings.active_provider === 'local_open_ai' &&
                        settings.local_model === m.model_id;
                      return (
                        <div
                          key={`${m.backend}-${m.model_id}`}
                          className="flex items-center justify-between gap-2 rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2 py-1"
                        >
                          <div className="min-w-0 truncate font-mono text-[10px] text-[#111113]">
                            {m.model_id}{' '}
                            <span className="text-[#787774]">
                              ({m.backend}
                              {m.is_vision_capable ? ' · vision' : ''})
                            </span>
                          </div>
                          <button
                            type="button"
                            onClick={() =>
                              setSettings((s) => ({
                                ...s,
                                active_provider: 'local_open_ai',
                                local_endpoint_url: m.endpoint_url,
                                local_model: m.model_id,
                              }))
                            }
                            className={`pz-btn shrink-0 rounded-[4px] px-2 py-0.5 font-mono text-[10px] font-medium ${
                              active
                                ? 'bg-[#111113] text-[#F4F4F0]'
                                : 'border border-[#DFDDD5] bg-[#FFFFFF] text-[#111113] hover:bg-[#F3F2EE]'
                            }`}
                          >
                            {active ? 'Active' : 'Select'}
                          </button>
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>
          </div>
        </section>

        {/* Card 2: Desktop Controls & Demo Mode */}
        <section className="rounded-[8px] border border-[#DFDDD5] bg-[#FFFFFF] p-5">
          <div className="border-b border-[#DFDDD5] pb-3">
            <h2 className="text-[14px] font-semibold leading-[1.1] tracking-[-0.02em] text-[#111113]">
              Desktop Controls &amp; Demo Mode
            </h2>
          </div>

          <div className="mt-4 grid grid-cols-1 gap-4 md:grid-cols-2">
            {/* Global hotkey */}
            <div>
              <span className="block font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                Global Hotkey
              </span>
              <div className="mt-2 flex flex-col gap-1.5">
                {HOTKEY_OPTIONS.map((hk) => {
                  const selected = settings.global_hotkey === hk;
                  return (
                    <button
                      key={hk}
                      type="button"
                      onClick={() => void handleHotkeyChange(hk)}
                      className={`pz-btn flex items-center justify-between rounded-[4px] border px-3 py-2 text-left ${
                        selected
                          ? 'border-[#111113] bg-[#F3F2EE]'
                          : 'border-[#DFDDD5] bg-[#FFFFFF] hover:bg-[#F9F9F8]'
                      }`}
                    >
                      <Kbd variant="light">{hk}</Kbd>
                      {selected && (
                        <span className="h-[6px] w-[6px] bg-[#FF4F00]" />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Mechanical switches + Preview */}
            <div className="flex flex-col justify-between gap-3 md:border-l md:border-[#DFDDD5] md:pl-5">
              <div className="flex flex-col gap-3">
                <div className="flex items-center justify-between gap-3">
                  <div>
                    <div className="text-[12px] font-medium text-[#111113]">
                      Launch on Windows Startup
                    </div>
                    <div className="text-[11px] text-[#787774]">
                      Starts resident in the system tray.
                    </div>
                  </div>
                  <Switch
                    checked={settings.autostart_enabled}
                    onChange={(v) => void handleAutostartToggle(v)}
                    ariaLabel="Launch on Windows Startup"
                  />
                </div>

                <div className="flex items-center justify-between gap-3 border-t border-[#DFDDD5] pt-3">
                  <div>
                    <div className="text-[12px] font-medium text-[#111113]">
                      Recording Mode (Show HUD in Screen Capture)
                    </div>
                    <div className="font-mono text-[10px] text-[#787774]">
                      Sets WDA_NONE for OBS / Snipping Tool
                    </div>
                  </div>
                  <Switch
                    checked={settings.recording_mode}
                    onChange={(v) => void handleRecordingModeToggle(v)}
                    ariaLabel="Recording Mode"
                    accent="orange"
                  />
                </div>
              </div>

              <div className="flex items-center justify-between gap-3 border-t border-[#DFDDD5] pt-3">
                <button
                  type="button"
                  onClick={() => void handleRunUiPreview()}
                  className="pz-btn inline-flex items-center gap-1.5 rounded-[4px] bg-[#111113] px-3 py-1.5 text-[12px] font-semibold text-[#F4F4F0] hover:opacity-90"
                >
                  <IconPlayPreview size={14} />
                  <span>Run 12s UI Preview</span>
                </button>
                <span className="flex items-center gap-1 font-mono text-[10px] text-[#787774]">
                  Cancel <Kbd variant="light">Esc×2</Kbd>
                </span>
              </div>
            </div>
          </div>
        </section>

        {/* Card 3: Live Engine Telemetry & Safety Strip */}
        <section className="rounded-[8px] border border-[#DFDDD5] bg-[#FFFFFF]">
          <div className="grid grid-cols-2 divide-y divide-[#DFDDD5] sm:grid-cols-4 sm:divide-x sm:divide-y-0">
            <div className="p-4">
              <div className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                Capture ms
              </div>
              <div className="mt-1 font-mono text-[18px] font-semibold tracking-[-0.02em] text-[#111113]">
                {snapshot.telemetry.capture_ms}
                <span className="ml-0.5 text-[11px] font-normal text-[#787774]">ms</span>
              </div>
            </div>
            <div className="p-4">
              <div className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                A11y Fast-Path
              </div>
              <div className="mt-1 font-mono text-[18px] font-semibold tracking-[-0.02em] text-[#111113]">
                {a11yPct}
                <span className="ml-1.5 text-[10px] font-normal text-[#787774]">
                  {snapshot.telemetry.a11y_fast_path_hits} hits
                </span>
              </div>
            </div>
            <div className="p-4">
              <div className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                Model TTFT
              </div>
              <div className="mt-1 font-mono text-[18px] font-semibold tracking-[-0.02em] text-[#111113]">
                {snapshot.telemetry.model_ttft_ms}
                <span className="ml-0.5 text-[11px] font-normal text-[#787774]">ms</span>
              </div>
            </div>
            <div className="p-4">
              <div className="flex items-center gap-1 font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                <IconShield size={12} />
                <span>Kill-Switch</span>
              </div>
              <div className="mt-1 flex items-center gap-1.5">
                <span className="h-[6px] w-[6px] bg-[#FF4F00]" />
                <span className="font-mono text-[12px] font-semibold text-[#111113]">ARMED</span>
                <Kbd variant="light">Esc×2</Kbd>
              </div>
            </div>
          </div>
        </section>

        {/* Collapsible Advanced Configuration */}
        <section className="rounded-[8px] border border-[#DFDDD5] bg-[#FFFFFF]">
          <button
            type="button"
            onClick={() => setAdvancedOpen((v) => !v)}
            className="flex w-full items-center justify-between px-5 py-3 text-left"
          >
            <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[#52525A]">
              Advanced Runtime, Safety &amp; Instructions
            </span>
            <IconChevron size={14} open={advancedOpen} className="text-[#52525A]" />
          </button>

          {advancedOpen && (
            <div className="flex flex-col gap-4 border-t border-[#DFDDD5] p-5 text-[12px]">
              {/* Speed presets */}
              <div>
                <span className="block font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  Speed Preset
                </span>
                <div className="mt-1.5 grid grid-cols-3 gap-2">
                  {(
                    [
                      ['deliberate', 'Deliberate', '450ms settle'],
                      ['balanced', 'Balanced', '160ms settle'],
                      ['fast', 'Fast', '45ms settle'],
                    ] as Array<[SpeedPreset, string, string]>
                  ).map(([id, label, desc]) => (
                    <button
                      key={id}
                      type="button"
                      onClick={() => setSettings((s) => ({ ...s, speed_preset: id }))}
                      className={`pz-btn rounded-[4px] border p-2 text-left ${
                        settings.speed_preset === id
                          ? 'border-[#111113] bg-[#F3F2EE]'
                          : 'border-[#DFDDD5] bg-[#FFFFFF] hover:bg-[#F9F9F8]'
                      }`}
                    >
                      <div className="font-semibold text-[#111113]">{label}</div>
                      <div className="font-mono text-[10px] text-[#787774]">{desc}</div>
                    </button>
                  ))}
                </div>
              </div>

              {/* Toggles */}
              <div className="flex flex-col gap-2.5 border-t border-[#DFDDD5] pt-3">
                <div className="flex items-center justify-between">
                  <span className="text-[#111113]">A11y Tree Fast-Path (&lt;15ms deterministic)</span>
                  <Switch
                    checked={settings.enable_a11y_fast_path}
                    onChange={(v) =>
                      setSettings((s) => ({ ...s, enable_a11y_fast_path: v }))
                    }
                    ariaLabel="Enable A11y Fast-Path"
                  />
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-[#111113]">Tier-2 Human Safety Gate</span>
                  <Switch
                    checked={settings.enable_safety_gate}
                    onChange={(v) => setSettings((s) => ({ ...s, enable_safety_gate: v }))}
                    ariaLabel="Enable Safety Gate"
                    accent="orange"
                  />
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-[#111113]">Debug Trace (writes screenshots to disk)</span>
                  <Switch
                    checked={settings.debug_trace_enabled}
                    onChange={(v) =>
                      setSettings((s) => ({ ...s, debug_trace_enabled: v }))
                    }
                    ariaLabel="Enable Debug Trace"
                  />
                </div>
              </div>

              {/* Numeric thresholds */}
              <div className="grid grid-cols-2 gap-3 border-t border-[#DFDDD5] pt-3">
                <label className="flex flex-col gap-1">
                  <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                    Preemption Threshold (px)
                  </span>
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
                    className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] outline-none focus:border-[#FF4F00]"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                    Kill-Switch Window (ms)
                  </span>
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
                    className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] outline-none focus:border-[#FF4F00]"
                  />
                </label>
              </div>

              {/* Optional local token */}
              <div className="flex items-center gap-2 border-t border-[#DFDDD5] pt-3">
                <input
                  type="password"
                  value={localKeyInput}
                  onChange={(e) => setLocalKeyInput(e.target.value)}
                  placeholder={
                    secrets.has_local_key
                      ? 'Local bearer token stored'
                      : 'Optional local server bearer token'
                  }
                  className="min-w-0 flex-1 rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] px-2.5 py-1.5 font-mono text-[11px] outline-none focus:border-[#FF4F00]"
                />
                <button
                  type="button"
                  onClick={() => void handleSaveLocalKey()}
                  className="pz-btn rounded-[4px] border border-[#DFDDD5] bg-[#FFFFFF] px-3 py-1.5 text-[11px] font-medium text-[#111113] hover:bg-[#F3F2EE]"
                >
                  Save Token
                </button>
              </div>

              {/* Custom instructions */}
              <label className="flex flex-col gap-1.5 border-t border-[#DFDDD5] pt-3">
                <span className="font-mono text-[10px] uppercase tracking-wider text-[#787774]">
                  Custom Instructions
                </span>
                <textarea
                  rows={3}
                  value={settings.custom_instructions}
                  onChange={(e) =>
                    setSettings((s) => ({ ...s, custom_instructions: e.target.value }))
                  }
                  placeholder="Optional persistent preferences (e.g. prefer keyboard shortcuts, keep callouts terse)."
                  className="rounded-[4px] border border-[#DFDDD5] bg-[#F9F9F8] p-2.5 font-mono text-[11px] text-[#111113] outline-none focus:border-[#FF4F00]"
                />
              </label>

              {/* Additional telemetry details */}
              <div className="grid grid-cols-4 gap-2 border-t border-[#DFDDD5] pt-3 font-mono text-[10px] text-[#52525A]">
                <div>A11Y MS: {snapshot.telemetry.a11y_ms}</div>
                <div>ACTION MS: {snapshot.telemetry.action_ms}</div>
                <div>STUCK REC: {snapshot.telemetry.stuck_recoveries}</div>
                <div>DROPPED: {snapshot.frames_dropped_static}</div>
              </div>
            </div>
          )}
        </section>
      </div>

      {/* Footer Save Bar */}
      <footer className="mt-4 flex items-center justify-between border-t border-[#DFDDD5] pt-4">
        <span className="flex items-center gap-1.5 font-mono text-[10px] text-[#787774]">
          <IconRefresh size={12} />
          Changes apply immediately on save
        </span>
        <button
          type="button"
          onClick={() => void saveSettings()}
          className="pz-btn rounded-[4px] bg-[#111113] px-4 py-2 text-[12px] font-semibold text-[#F4F4F0] hover:opacity-90"
        >
          Save Settings
        </button>
      </footer>
    </div>
  );
}
