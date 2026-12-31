# ADR-0002: Per-Window Adaptive Hub Switch, Non-Closing Desktop Hot-Switch & Offline-Only `state.vscdb` Mutation

- **Status:** Accepted
- **Date:** 2026-12

## Context
Developers often keep multiple project windows open simultaneously (some idle, some actively streaming long AI agent turns alongside integrated terminals and debug sessions), while Electron's `BaseStorageMain` caches `globalStorage/state.vscdb` in RAM and overwrites on-disk changes upon window exit.

## Decision
1. **Zero Window Closes:** Never quit or relaunch open VS Code, Antigravity IDE, or standalone Antigravity Desktop (`AG App`) windows, and never auto-launch stopped clients (`mode: "credentials_only"`).
2. **Per-Window Adaptive IDE Partitioning (`window_host_pid`):**
   - **Idle Windows (`Case 2`, `0` running cascades):** Switch in-place via `GetAuthStatus` RPC on the live `agy --hub` (`0` kills, `0` extension restarts).
   - **Active-Thread Windows (`Case 1`, `>= 1` running cascades):** Never call `GetAuthStatus` / `/Restart` (which cancels turns); terminate only that window's child `agy --hub`, guard staggered `RUNNING` resume checkpoints across `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and trigger `antigravity.reconnect` at `0ms` backoff.
3. **Offline-Only `state.vscdb` Writes:** Mutate `state.vscdb` (with pre-write `.vscdb.backup`, `busy_timeout(2000ms)`, and `IMMEDIATE` transactions) **exclusively while the target client is closed**.

## Consequences
- **Positive:** Zero terminal/debugger disruption; `< 300ms` zero-reload switch for idle windows; `1–2s` automatic active-chat turn continuation across concurrent windows; zero SQLite corruption races against Electron RAM caches.
- **Trade-Off:** Running standalone `Antigravity Desktop` (`classic`) hot-switches child `language_server` processes without closing the window, interrupting in-progress Desktop-only turns unless closed beforehand.
