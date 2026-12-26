# Contributing to Pilot Zero

Thank you for helping improve **Pilot Zero**.

## Development Setup

### Prerequisites
- **Node.js** 20+ and `npm`
- **Rust** stable toolchain (`edition = 2021`)
- **Windows:** Visual Studio Build Tools (C++ workload) + Windows 11 SDK + WebView2 Runtime
- **macOS / Linux:** Platform Tauri v2 prerequisites (Xcode CLT / WebKitGTK + `libxdo` dev headers)

### Workspace Layout
- `crates/pilotzero-core` — Shared protocol types, normalized `[0, 1000]` coordinates, state machine, drop-oldest ring buffer, `ActionVerifier`
- `crates/pilotzero-capture` — Native screen capture (DXGI/WGC/BitBlt), `dHash` diffing, SIMD resize & parallel AVX2 JPEG encoding
- `crates/pilotzero-a11y` — Dedicated MTA UIAutomation / cross-platform Accessibility backend + semantic element index
- `crates/pilotzero-audio` — Pure-Rust zero-DLL WASAPI capture/playback + local VAD with anti-echo barge-in guard
- `crates/pilotzero-input` — Low-level input injector + independent lock-free `pilotzero-killswitch` thread
- `crates/pilotzero-safety` — Tier-1 deterministic safety policy engine + Tier-2 HMAC-SHA256 approval tickets
- `crates/pilotzero-llm` — `AgentProvider` trait, Gemini Live/Helium client, local OpenAI-compatible/Ollama client, hybrid router
- `src-tauri/` — Tauri v2 shell, multi-window HUD manager, system tray, single-instance guard, OS keyring
- `src/` — React 19 + TypeScript strict + Tailwind CSS + Zustand UI (Command Pill, Overlay HUD, Settings)
- `tests/` — Integration tests, capture & 10-scenario desktop benchmarks, mock WebSocket voice E2E, live Windows E2E

## Verification Gates

Before opening a pull request, ensure all checks pass:

```bash
# Frontend
npm run typecheck
npm run test:ui
npm run build

# Rust
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -- --nocapture

# Release benchmarks
cargo test -p pilotzero-tests --test desktop_benchmark --release -- --nocapture
```

## Coding Standards
- **No placeholders or stubs:** `clippy::todo`, `clippy::unimplemented`, and `clippy::dbg_macro` are denied workspace-wide.
- **No `std::sync::Mutex` across `.await`:** Use bounded channels or `tokio::sync::RwLock`.
- **No raw frames or audio over WebView IPC:** Keep JSON payloads strictly under `5 KB`.
- **Lock-free hook callbacks:** Low-level keyboard/mouse hooks must perform strictly atomic operations (no heap allocations, no locks, no logging).
- **Zero-DLL portability:** Avoid adding external runtime DLL dependencies to the Windows release binary.
