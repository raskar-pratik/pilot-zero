<p align="center">
  <img src="docs/banner.png" alt="Pilot Zero — Free, real-time desktop AI agent" width="100%" />
</p>

# Pilot Zero

**Pilot Zero** is an open-source, zero-cost, cross-platform, real-time desktop control and visual co-pilot agent built with **Tauri v2 (Rust)**, **Tokio**, and **React 19**.

---

## Release Downloads (`v1.0.1`)

Grab ready-to-run Windows binaries directly from [GitHub Releases](https://github.com/raskar-pratik/pilot-zero/releases/tag/v1.0.1):

| Artifact | Best For | Notes |
|---|---|---|
| **`Pilot Zero_1.0.1_x64-setup.exe`** | Recommended installer | Per-user NSIS setup (no admin UAC required), Start Menu & tray integration |
| **`pilotzero.exe`** | Zero-DLL portable | Single standalone executable, zero companion DLLs |

It sees your desktop continuously, listens and speaks with full-duplex barge-in, acts deterministically via native Accessibility APIs before falling back to vision grounding, and protects you with a hardware-isolated kill switch and 2-tier safety gate.

- **Act Mode:** Operates desktop apps via native Accessibility Tree (`UIAutomation` / `AXUIElement` / `AT-SPI2`) + vision grounding + OS input injection with closed-loop action verification and ROI stuck-loop recovery.
- **Guide Mode:** Draws crisp circles, arrows, bounding highlights, and concise callouts on a transparent, click-through full-screen HUD overlay without moving your cursor.
- **Zero Mandatory Cost:** Works with the free Google AI Studio Gemini tier (`gemini-live-1` / `gemini-helium`) **or** 100% offline with local Ollama / `llama.cpp` vision models (`Holo3`, `MAI-UI`, `Qwen3-VL`, `Gemma 4`).
- **Privacy by Default:** Raw frames and audio stay strictly in bounded RAM ring buffers and are wiped immediately. API keys live exclusively in your OS native keychain.

---

## Architecture

```mermaid
flowchart TB
    subgraph UI["Tauri v2 WebView (JSON-only IPC, < 5 KB)"]
        PILL["Command Pill\n(Voice / Text / Mode)"]
        HUD["Click-Through Overlay HUD\n(Rings, Arrows, Approvals)"]
        SETTINGS["Settings & Telemetry\n(Keyring, Models, Hotkey)"]
    end

    subgraph RUST["Pilot Zero Native Rust Runtime"]
        CAP["pilotzero-capture\nDXGI / WGC / BitBlt\ndHash + 720p AVX2 JPEG"]
        A11Y["pilotzero-a11y\nDedicated MTA Thread\nUIA / AX / AT-SPI2"]
        AUDIO["pilotzero-audio\nPure-Rust WASAPI\nVAD + Anti-Echo Barge-In"]
        INPUT["pilotzero-input\nSendInput Injector +\nLock-Free Kill Switch"]
        SAFETY["pilotzero-safety\nTier-1 Policy Engine +\nHMAC-SHA256 Tier-2 Tickets"]
        ROUTER["pilotzero-llm\nHybrid Cascade Router\nA11y Fast-Path -> Vision"]
        VERIFY["pilotzero-core\nActionVerifier + State Machine\nROI Stuck-Loop Recovery"]
    end

    subgraph MODELS["Providers"]
        GEMINI["Gemini Live / Helium\n(Free Cloud Tier)"]
        LOCAL["Ollama / llama.cpp\n(100% Offline, $0)"]
    end

    CAP --> ROUTER
    A11Y --> ROUTER
    AUDIO --> ROUTER
    ROUTER --> GEMINI
    ROUTER --> LOCAL
    ROUTER --> SAFETY
    SAFETY --> INPUT
    SAFETY --> VERIFY
    VERIFY --> CAP
    INPUT -. "Esc x 2 / >15px move\nAtomicBool flag" .-> RUST
    RUST -- "< 5 KB JSON events" --> UI
```

### Core Architectural Invariants
1. **Zero Raw Frames or Audio Over WebView IPC:** Capture, dHash diffing, JPEG encoding, WASAPI audio, and LLM streaming run exclusively in Rust actors. The WebView receives only lightweight JSON updates (`< 5 KB`).
2. **Normalized `[0, 1000]` Coordinate Space:** Mapped to physical pixels strictly inside Rust with Per-Monitor V2 DPI awareness across mixed-DPI multi-monitor setups.
3. **Ephemeral RAM-Only Buffers:** Drop-oldest ring buffers (`capacity <= 4`) prevent latency accumulation and avoid disk writes.
4. **Hardware Kill-Switch Isolation:** Low-level `WH_KEYBOARD_LL` / `WH_MOUSE_LL` callbacks run on an independent OS thread (`pilotzero-killswitch`) doing strictly lock-free atomic operations — zero heap allocations, zero locks, zero logging.

---

## Quick Start (2 Steps)

### 1. Download & Install
Grab the latest Windows installer (`Pilot Zero_1.0.0_x64-setup.exe`, per-user install, no admin UAC required) or the standalone zero-DLL portable binary (`pilotzero.exe`) from Releases.

Press **`Ctrl+Shift+Space`** (configurable to `Alt+Space` or `Ctrl+Space` in Settings) to open the Command Pill.

### 2. Choose Your Free Backend
- **Path A — Instant Free Cloud:** Open **Settings → First-Run Quick Setup**, paste a free API key from Google AI Studio (stored in Windows Credential Manager via OS Keyring), and click **Test Connection**.
- **Path B — 100% Offline ($0):** Install/run Ollama or `llama.cpp`. Pilot Zero auto-detects local endpoints (`127.0.0.1:11434`, `127.0.0.1:8080`), ranks 2026 vision/computer-use models (`holo3`, `mai-ui`, `qwen3.5`, `qwen3-vl`, `gemma4`, `phi-4-reasoning-vision`, `glm-4.6v`, `qwen2.5-vl`, `llava`), and offers one-click Ollama model pulls (`qwen3-vl:8b`, `gemma4:e2b`).

---

## Benchmarks

Benchmarks are split honestly into internal engine microbenchmarks and live OS media pipeline measurements on Windows 11 (`1920x1080`, `125%` DPI, release build).

### Internal Engine Microbenchmarks (`desktop_benchmark --release`)

| # | Scenario | Measured | Budget | Status |
|---|---|---|---|---|
| 1 | A11y single-click resolution (in-memory index) | `0.005 ms avg` | `< 15.0 ms` | PASS |
| 2 | 5-step hybrid A11y + VLM routing split | `3 A11y / 2 VLM (0.04 ms)` | `3/2 split` | PASS |
| 3 | HiDPI `125% / 150% / 200%` coordinate round-trip | `0 px drift` | `0 px` | PASS |
| 4 | Stuck-loop ROI escalation + circuit breaker | `2 recoveries, trip@4` | `ROI@2, trip@4` | PASS |
| 5 | 20-callout Guide HUD IPC JSON payload | `2,534 bytes` | `< 5,120 bytes` | PASS |
| 6 | Safety Tier-1 (32 adversarial & benign cases) | `23/23 caught, 0 FP` | `100% / 0 FP` | PASS |
| 7 | HMAC-SHA256 Tier-2 single-use ticket check | `1st ok, replay/forge blocked` | `0 replays` | PASS |
| 8 | Barge-in VAD + lock-free playback ring flush | `0.0002 ms` | `< 20.0 ms` | PASS |
| 9 | `Esc x 2` atomic kill-switch preemption | `0.0007 ms` | `< 10.0 ms` | PASS |
| 10 | 5,000-cycle drop-oldest ring soak test | `len=4, evict=4996, 0.01 ms` | `len<=4, 0 panics` | PASS |

### Live Capture & Media Pipeline
- **1920×1080 → 1280×720 AVX2 3-strip parallel JPEG (`DRI`/`RST`):** `~5.3 ms – 8.3 ms` post-capture encode in release mode (`< 10 ms` budget), `71.4 KB` payload (`< 75 KB` budget).
- **Independent Decode Verification (`zune-jpeg`):** Exact `1280×720` round-trip decode, zero errors, `PSNR = 33.09 dB` on a synthetic desktop UI frame with sharp text and borders.

> **End-to-End Real-World Latency Note:** Microbenchmark numbers above measure Pilot Zero's internal Rust overhead only. Total wall-clock turn time during live desktop tasks also includes provider model TTFT (cloud network RTT or local GPU inference), live OS UIAutomation traversal, and the `250–350 ms` adaptive post-action settle window used by `ActionVerifier`.

---

## Safety & Privacy Model
- **Human-Priority Preemption:** Physical mouse movement `> 15 px` or any keypress pauses agent input immediately via the lock-free `pilotzero-killswitch` thread.
- **Unconditional Hard Kill (`Esc × 2` within 1000 ms):** Aborts in-flight actions, flushes assistant audio playback, and clears the overlay.
- **2-Tier Safety Gate:** High-risk actions (destructive shell commands, registry edits, password/API-key entry, payments/wire transfers, email sends) pause execution, highlight the target in amber on the overlay, and require explicit human approval (`Enter` / `Esc`) backed by single-use HMAC-SHA256 tickets.
- **No Telemetry, No Disk Persistence:** Frames and PCM audio stay in RAM ring buffers. Secrets are stored strictly in OS native keychain (`pilotzero` service via `keyring`).

---

## Building from Source

```bash
# Frontend checks
npm ci
npm run typecheck && npm run test:ui && npm run build

# Rust checks & tests (Windows with MSVC Build Tools + Windows 11 SDK)
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -- --nocapture

# Standalone EXE + per-user NSIS installer
npm run tauri build -- --bundles nsis
```

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md) for guidelines and disclosure policy.

## License
Licensed under the [Apache License 2.0](LICENSE).
