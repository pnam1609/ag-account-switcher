# QA Suite 04 — PKCE OAuth2, CloudCode Telemetry, Failover Policy & Secret Redaction (`TC-TLM-*`, `TC-POL-*`, `TC-SEC-*`, `TC-OAU-*`)

Covers `core/src/{auth,telemetry,policy}/mod.rs`, `core/src/utils/redact.rs`, `extension/src/utils/redact.ts`, `core/tests/{telemetry_and_policy,proptest_invariants,cli_contract}.rs`, and `extension/test/run-qa.mjs`.

---

## `TC-TLM-001` — CloudCode Multi-Account Partial Outage, `403` Blocks & Models Fallback (Chaos Tour 1.3)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/telemetry_and_policy.rs::telemetry_grouped_summary_discovers_tier_and_persists_quota` & `telemetry_batch_handles_validation_blocked_tos_suspended_and_models_fallback`
- **Preconditions:** Loopback CloudCode HTTP mock server + isolated 3-account vault.
- **Trigger:** Refresh vault quotas when Account 1 receives `403 VALIDATION_REQUIRED`, Account 2 receives `403 TOS_VIOLATION`, and Account 3 receives `503` on `retrieveUserQuotaSummary` followed by `200` on `fetchAvailableModels`.
- **Expected Invariants:**
  1. Account 1 persists `validation_blocked = true`; Account 2 persists `banned = true` & `is_forbidden = true`.
  2. Account 3 transparently falls back to `fetchAvailableModels` and saves Gemini/Claude percentages without batch failure.

## `TC-TLM-002` — Automatic `X-Aicode-Account-Track: consumer` Retry on `403` Track Mismatch
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/telemetry_and_policy.rs::telemetry_retries_with_consumer_track_header_on_403_consumer_mismatch`
- **Trigger:** Non-default `project_id` returns `403` `"Consumer subscription track header required"` on pass 0.
- **Expected Invariants:** Client retries immediately with `X-Aicode-Account-Track: consumer` on pass 1 and succeeds.

## `TC-TLM-003` — Google Verification (`validation_url`), Suspension Appeal (`appeal_url`), Phishing Sanitization & Closed-Loop Recovery Across All Surfaces (Chaos Tour 7.2 & 8.1–8.3)
- **Tier:** `[AI-E2E-IDE]` + `[AI-UNIT-PROPTEST]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/telemetry_and_policy.rs::google_action_url_extraction_and_sanitization_reject_phishing_and_fall_back_safely` & `telemetry_extracts_sanitizes_persists_and_clears_validation_and_appeal_urls`, `extension/test/run-qa.mjs`, and `extension/e2e/specs/09-degraded-states-and-closed-loop-recovery.e2e.ts`
- **Trigger:** Exercise `403 VALIDATION_REQUIRED` (`metadata.validation_url`, `google.rpc.Help` `links[]`, `metadata.validation_learn_more_url`, omitted/phishing URLs), `403 TOS_VIOLATION` (with and without valid `appeal_url`), `validation_blocked + 400 invalid_grant` crossover, freshly added `quota: null` first-poll `403`, `503 -> fetchAvailableModels` recovery, and concurrent double-clicks on `[Verify]` across Hero Card, Standby Card, Status Bar, Hover SVG Tooltip, QuickPick row selection, and Notification Toast CTAs (`Copy Verification/Appeal URL`, `Refresh Status`, `Re-authenticate (OAuth)`).
- **Expected Invariants:**
  1. Malicious non-`https://*.google.com` or insecure `http://` action URLs are stripped to `None` before IPC/UI, rendering `[Check]` (`Account suspended by Google`) and fallback Warning Toasts with `0` `openExternal` calls.
  2. Clicking blocked rows in QuickPick or `[Verify]`/`[Appeal]` on Hero/Standby cards routes through `verifyOrReauthAccount` with `verifyInFlight` single-flight protection, opens exact Google URLs, preserves `preferredChannel` on OAuth fallback, pivots automatically to OAuth PKCE on `invalid_grant`, and clears stale URLs on recovery.

## `TC-TLM-004` — Tiered Passive Quota Polling, Cross-Window Lease, `24h` Tier Cache, `HTTP 429` Non-Amplification & Elemental Pool Parity
- **Tier:** `[AI-UNIT-PROPTEST]` + `[AI-E2E-IDE]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/telemetry_and_policy.rs::telemetry_passive_cross_window_poll_lease_deduplicates_and_manual_bypasses_lease`, `telemetry_passive_tiered_standby_cadence_and_pre_failover_on_demand_refresh`, `telemetry_24h_load_code_assist_cache_skips_redundant_posts_in_passive_mode`, `telemetry_http_429_retry_after_stops_immediately_without_amplification_and_preserves_cache`, `telemetry_elemental_pools_named_model_preservation_prod_endpoints_dynamic_ua_and_bounded_concurrency`, `core/tests/cli_contract.rs`, and `extension/test/run-qa.mjs`
- **Trigger:** Exercise `quota --passive` across multi-window lease deduplication (`.quota-poll-lease.json`), tiered standby cadence (active vs. banned/validation-blocked vs. `100%` unused `< 30m` vs. partial `< 15m` vs. pre-failover `active_pct <= threshold`), `24h` `loadCodeAssist` cache hit vs. manual re-probe, `HTTP 429` with `Retry-After` across 3 summary + 3 model endpoints, Elemental model pool classification (`carbon`, `neon`, `helium`, `hydrogen`, `argon`, `orchestrator`, `haiku`, `gpt`), `NamedModel` preservation, bounded concurrency (`<= 3`), and `±15%` jittered timer teardown.
- **Expected Invariants:**
  1. Sibling passive polls within `0.8 * pollIntervalSeconds` return cached profiles with `skipped_by_lease = true` and `0` upstream HTTP requests, while explicit manual `quota` bypasses the lease.
  2. `HTTP 429` stops immediately after `1` upstream request (zero fallback/sandbox amplification), clamps `Retry-After` to `30..=900s` (default `60s`), suppresses passive retries during cooldown, and preserves cached percentages without setting `is_forbidden = true`.
  3. `retrieveUserQuotaSummary` never wipes `snapshot.models` to empty, and multi-account refreshes stay bounded to `<= 3` concurrent in-flight HTTP calls.

## `TC-POL-001` — Auto-Switch Failover Safety, Hysteresis, `7d` Reserve & Tier Tie-Break
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases + boundary unit test) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_failover_policy_safety_and_monotonicity` & `core/tests/telemetry_and_policy.rs::policy_boundaries_exact_threshold_hysteresis_7d_reserve_and_tier_tiebreak`
- **Trigger:** Evaluate `select_failover_candidate` across randomized 1..10 standby pools and exact boundaries (`active = 6%` vs `5%` at `threshold = 5%`, `min_gain = 10%`, candidate with `5h = 99%` but `7d = 0%`, tied `80%` `Pro` vs `Google AI Ultra`, and `model:Claude-Sonnet` pool).
- **Expected Invariants:**
  1. Never recommends switching when healthy active account is `> threshold` (`6% > 5%`).
  2. Never selects active, `disabled`, `banned`, `validation_blocked`, `is_forbidden`, `reserve_7d == 0%`, or `< active + min_gain` candidates.
  3. Breaks equal-quota ties deterministically by plan tier (`Ultra > Enterprise/Team > Pro > Plus > Free`).

## `TC-POL-002` — Total IEEE-754 Floating-Point Bitspace Safety (`fraction_to_pct`)
- **Tier:** `[AI-AUTO]` (`proptest` 128 arbitrary `u64` bit patterns) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_fraction_to_pct_total_ieee754_safety`
- **Trigger:** Convert arbitrary `u64` bit patterns (`NaN`, `+Inf`, `-Inf`, `-0.0`, subnormals, `> 1.0`) via `f64::from_bits` into `fraction_to_pct`.
- **Expected Invariants:** Always returns `0..=100` with zero panics or undefined casts.

## `TC-POL-003` — Live Hub Quota Override (`--active-pct`), Settings/Webview Trigger Parity & Fail-Closed CLI Auto-Switch Loop (Chaos Tour 3.4 & 7.1–7.3)
- **Tier:** `[AI-SANDBOX]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/telemetry_and_policy.rs::policy_live_active_pct_override_handles_missing_and_stale_snapshots_and_boundaries`, `core/tests/cli_contract.rs::cli_recommend_fallback_supports_live_active_pct_and_rejects_malformed_arg`, `core/tests/domain_spec_codec_and_targets.rs::auto_switch_cli_safety_enforces_fail_closed_host_and_wsl_guards`, and `extension/test/run-qa.mjs` (`Full-Loop Auto-Switch & Low-Quota Alert E2E`)
- **Trigger:** Seed an isolated vault where active account disk quota is stale (`45%`) or missing (`None`) while live `agy --hub` telemetry (`lastLocalData`) reports `4%` (`<= 10%` threshold); exercise Auto-Switch OFF (`Low Quota` prompt + `Mute` + auto-unmute on `75%` recovery), enabling Auto-Switch from Webview (`updateAutoSwitch`), changing `quotaAlertThreshold` from native VS Code Settings (`handleConfigurationChange`), back-to-back refreshes within `60s` cooldown, and standalone host/WSL `agy` CLI active probes.
- **Expected Invariants:**
  1. `resolveLiveActivePoolPct` forwards `--active-pct 4` to `ag-switcher-core recommend-fallback`, triggering immediate failover or low-quota alert with `0s` lag; malformed `--active-pct` rejects with `INVALID_ARGS`.
  2. Both Webview and native VS Code Settings triggers evaluate failover immediately, respect the `60s` `AUTO_SWITCH_COOLDOWN_MS` guard, and never close IDE windows (`0` `workbench.action.quit`).
  3. `verify_auto_switch_cli_safety_with` allows manual switches unconditionally, aborts `--auto` fail-closed when host or WSL standalone `agy` CLI is active or `WslCliSafety::Unverifiable`, and logs silently to `OutputChannel` without modal error spam.

## `TC-SEC-001` — End-to-End Zero-Secret Redaction Across Rust, IPC, Logs & UI (Chaos Tour 2.5)
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases + E2E probes) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_secret_redaction_never_leaks_tokens`, `core/tests/cli_contract.rs::cli_error_envelopes_and_stdin_secret_redaction_never_leak_credentials`, and `extension/test/run-qa.mjs` (`redact.ts`, `logger.ts`, `lsClient.ts`, `CoreClient`)
- **Trigger:** Inject realistic `ya29.*`, `1//*`, `eyJ*.*.*`, `GOCSPX-*`, `sk-*`, `agk_*`, `"client_secret"`, and `Authorization: Bearer *` secrets into error payloads, `stdin` invalid token inputs, HTTP `500` responses, and `OutputChannel` logger calls.
- **Expected Invariants:** Zero raw token substrings survive anywhere in `stdout`, `stderr`, `CoreError.message`, or `OutputChannel` lines; helpful non-secret validation hints and UTF-8 text remain readable.

## `TC-OAU-001` — Loopback PKCE `S256` NDJSON Streaming & CSRF `state` Tamper Rejection (Chaos Tour 1.2)
- **Tier:** `[AI-SANDBOX]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/cli_contract.rs::cli_oauth_login_streams_ndjson_pkce_auth_url_and_rejects_csrf_state_mismatch` & `extension/test/run-qa.mjs` (`Real Sidecar IPC E2E Contract`)
- **Trigger:** Spawn `ag-switcher-core --json oauth-login --channel unified` (directly and via `CoreClient.startOAuthLogin`), inspect NDJSON line 1, and send `GET /oauth-callback?code=fake&state=wrong` to `redirect_uri`.
- **Expected Invariants:**
  1. Line 1 immediately emits `{"event":"auth_url",...}` bound strictly to `http://127.0.0.1:<ephemeral>` (never `0.0.0.0`) with `code_challenge_method=S256`.
  2. Forged `state` receives `HTTP 400 Bad Request`, listener shuts down immediately, and final JSON envelope rejects with `code: "OAUTH_FAILED"`.

## `TC-OAU-002` — Zero-Zombie Windows `stdin` Subprocess Exit & Remote-SSH `manual_input` CSRF Verification
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/auth/mod.rs::tests::manual_oauth_stdin_parser_accepts_manual_input_key_and_enforces_csrf_state` & `extension/test/run-qa.mjs` (`SwitcherController In-Place Hub Hot-Reconnect...`)
- **Trigger:** Complete both browser loopback OAuth and Remote-SSH `submitManualInput` (`{"manual_input": "http://127.0.0.1:<port>/oauth-callback?code=...&state=..."}`) while child `stdin` is open, plus test mismatched `state` and malformed JSON keys.
- **Expected Invariants:**
  1. `CoreClient.startOAuthLogin` closes `readline` and ends `child.stdin` on resolve/reject/cancel, and `ag-switcher-core` calls `Runtime::shutdown_background()` so `0` background processes linger.
  2. `parse_manual_oauth_stdin_line` parses `manual_input` / `callback_url` / `input` (including scheme-less `127.0.0.1:...` copies), never treats raw JSON objects as OAuth codes, and rejects missing or mismatched CSRF `state`.
