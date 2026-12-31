# ADR-0001: Hybrid Thin TypeScript Host + Statically Linked Rust Sidecar Over Native `.node` Addons or Daemons

- **Status:** Accepted
- **Date:** 2026-12

## Context
VS Code and Antigravity IDE forks (`Cursor`, `Windsurf`, `VSCodium`) upgrade Electron and Node ABI versions frequently across 6 OS/CPU targets (`win32-x64`, `win32-arm64`, `darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`). Multi-account switching requires SQLite transactions, Protobuf encoding, authenticated cryptography, OS Keyring access (`CredWriteW` / `security-framework` / `libsecret`), and parent-child process tree inspection.

## Decision
Keep the VS Code Extension Host (`extension/`) as a **zero-runtime-dependency Vanilla TypeScript bundle** (`esbuild`) that invokes a single statically self-contained **Rust sidecar binary (`ag-switcher-core`)** on demand via `child_process.execFile` / `spawn` (`shell: false`, `--json` stdout envelope, `stdin` secret delivery, `0 MB` idle sidecar RAM). Bundle `rusqlite` (`features = ["bundled"]`) and `reqwest` (`rustls-tls`) inside the Rust binary.

## Consequences
- **Positive:** Immune to Electron/Node ABI breakage across VS Code & Antigravity IDE updates; zero native `.node` addons (`@vscode/sqlite3`, `keytar`); zero background daemon RAM when idle; deterministic CLI contract testable independently of VS Code (`core/tests/cli_contract.rs`).
- **Rejected Alternatives:**
  - *Native `.node` addons (N-API / `sqlite3` / `keytar`):* Fragile across Electron upgrades and corporate endpoint security Policies.
  - *Persistent background HTTP/gRPC daemon:* Wastes idle RAM and creates port/auth attack surface for an operation that runs once per minute or on user click.
