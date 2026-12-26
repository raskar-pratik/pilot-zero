# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `1.0.x` | Yes |

## Security Architecture

Pilot Zero is engineered to operate on live desktop environments with minimal attack surface:

- **Ephemeral RAM-Only Media:** Raw screen captures and PCM16 audio buffers remain exclusively in bounded drop-oldest RAM ring buffers and are zeroized/overwritten continuously. No screenshots or recordings are persisted to disk unless a user explicitly enables Debug Trace mode.
- **OS Keyring Secret Storage:** Provider API keys are stored strictly in the native OS credential vault (`pilotzero` service via `keyring` — Windows Credential Manager, macOS Keychain, Linux Secret Service). Keys are never written to plaintext config files, never logged, and never sent back over WebView IPC.
- **Strict WebView IPC Boundary:** Only compact JSON control/state updates and overlay draw commands (`< 5 KB`) cross the Tauri IPC boundary. Raw image frames and audio streams remain strictly inside Rust actors.
- **Tier-1 Deterministic Safety Engine:** High-risk actions (destructive shell/PowerShell commands, registry modifications, password/credential fields, checkout/payment actions, message/email sends) are intercepted deterministically before OS injection.
- **Tier-2 Single-Use HMAC-SHA256 Approval Tickets:** Irreversible actions require explicit human confirmation (`Enter` to approve, `Esc` to cancel) using single-use expiring approval tickets that reject replays and forged IDs.
- **Hardware-Isolated Kill Switch (`Esc × 2`):** Low-level keyboard and mouse hooks run on an independent OS thread (`pilotzero-killswitch`) executing strictly lock-free atomic operations (no heap allocations, no mutex locks, no logging). Every mouse/keyboard syscall checks the atomic kill/preemption flag immediately prior to execution.

## Reporting a Vulnerability

If you discover a security vulnerability in Pilot Zero:

1. **Do not** open a public GitHub issue with exploit details.
2. Submit a private advisory through GitHub Security Advisories on the repository (or contact the maintainers privately).
3. Include a clear description, affected version, reproduction steps, and potential impact.

We aim to acknowledge reports within 48 hours and provide a fix or mitigation plan promptly for confirmed issues.
