# Architecture Decision Records (ADRs)

This directory records significant architectural decisions made in **AG Account Switcher** so contributors and maintainers have permanent context on *why* key system constraints exist.

---

## ADR Index

| ID | Title | Status |
| :--- | :--- | :---: |
| [ADR-0001](./0001-hybrid-rust-sidecar-over-native-node-addons.md) | Hybrid Thin TypeScript Host + Statically Linked Rust Sidecar (`execFile --json`) Over Native `.node` Addons or Daemons | Accepted |
| [ADR-0002](./0002-per-window-adaptive-hub-switch-and-offline-vscdb.md) | Per-Window Adaptive Hub Switch (`Case 1` / `Case 2`), Zero-Interrupt Desktop & CLI Auto-Resume, and Offline-Only `state.vscdb` Mutation | Accepted |
| [ADR-0003](./0003-hkdf-aead-profile-aad-vault-and-keyring-slot-isolation.md) | Profile-Bound HKDF + AES-256-GCM Vault (`agsv3:`), Advisory Locking & Strict `go-keyring` Unified/Standard Slot Isolation | Accepted |

---

## When & How to Add a New ADR

Create a new `000X-short-kebab-title.md` **only after** a major architectural proposal (debated in GitHub Discussions / RFCs) is accepted for implementation. Keep each ADR concise (`<= 50` lines) using four sections:
1. **Status:** `Proposed` | `Accepted` | `Superseded by ADR-000Y`
2. **Context:** Technical problem, platform constraints across Windows/Linux/macOS, and forces in tension.
3. **Decision:** Exact architecture and invariants adopted.
4. **Consequences:** Positive outcomes, explicit trade-offs, and rejected alternatives.
