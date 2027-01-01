# Dirty Stress Fixtures & Automated UI Validation Reference

Distilled from `microsoft/vscode/.github/skills/validate-ui-scenario`, `pbakaus/impeccable/skill/reference/{harden,critique-rubric}`, and `ag-account-switcher` `protocol.rs` / `types.ts`.

---

## 1. Hostile Dirty Stress Fixture Dataset (`ListResponse`)

Feed this exact fixture shape into Status Bar, QuickPick, Tooltip, 2-Tab Sidebar Webview (`Accounts` & `Activity`), and Activity & Cost Explorer tests (mocking `CoreClient.list()` in Headless Chromium / QA harness):

```json
{
  "clients": {
    "ide": { "running": true, "active_account_id": "acc-long-01", "active_email": "very.long.enterprise.engineering.automation.service.account.subteam.production.cluster.001@extremely-long-corporate-subdomain-example-organization.internal.example.com" },
    "classic": { "running": false, "version": "2.42.0" },
    "agy": { "running": true, "active_account_id": "acc-long-01" }
  },
  "accounts": [
    {
      "id": "acc-long-01",
      "email": "very.long.enterprise.engineering.automation.service.account.subteam.production.cluster.001@extremely-long-corporate-subdomain-example-organization.internal.example.com",
      "name": "🔥 開発チーム / فريق التطوير — Primary Production Account [DO NOT CLIP]",
      "channels": ["standard", "unified", "gcp", "standard", "vertex-eu", "vertex-us", "legacy-extra"],
      "has_device_profile": true,
      "disabled": false,
      "banned": false,
      "validation_blocked": false,
      "active_on": ["ide", "agy"],
      "last_used": 1798500000,
      "quota": {
        "claude_pct": 4,
        "gemini_pct": 100,
        "subscription_tier": "Ultra",
        "last_updated": 1798500000,
        "is_forbidden": false,
        "groups": [
          {
            "display_name": "Claude / 3P",
            "buckets": [
              { "bucket_id": "c-5h", "window": "5h", "remaining_fraction": 0.04, "reset_time": "2h 14m" },
              { "bucket_id": "c-wk", "window": "weekly", "remaining_fraction": 0.62, "reset_time": "4d 10h" }
            ]
          },
          {
            "display_name": "Gemini",
            "buckets": [
              { "bucket_id": "g-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "4h 55m" },
              { "bucket_id": "g-wk", "window": "weekly", "remaining_fraction": 0.88, "reset_time": "5d 02h" }
            ]
          }
        ]
      }
    },
    {
      "id": "acc-blocked-02",
      "email": "locked+validation[test](https://evil.example)@gmail.com",
      "channels": ["standard"],
      "has_device_profile": false,
      "disabled": false,
      "banned": false,
      "validation_blocked": true,
      "active_on": [],
      "last_used": 1798400000,
      "quota": { "claude_pct": 0, "gemini_pct": 0, "last_updated": 1798400000, "is_forbidden": true, "groups": [] }
    }
  ]
}
```

**Extend the `accounts` array programmatically in tests with:**
- **30 duplicate-label accounts** (`id: "dup-01".."dup-30"`, all sharing `name: "Shared Team Account"` and `email: "team@corp.example"`, varying `claude_pct` / `gemini_pct` and `channels` with duplicates) to verify:
  - Selection/switch dispatches by unique `account.id`, never by label/email collision.
  - Inline channel/client chips are deduplicated and capped (`<= 3–4` visible + `+N`).
- **150-character path errors** (e.g., `C:\Users\very-long-username\Documents\nested\folder\...\antigravity-accounts-backup.json` or `/home/dev/.antigravity-server/...`) passed through error toasts and OutputChannel.
- **Empty & Fault States:** `accounts: []`, `quota: undefined`, `CORE_BINARY_MISSING`, and slow `switch` (`3000ms` delay) with 5 rapid clicks.

---

## 2. Stress Matrix Assertions (Pass / Auto-Reject Criteria)

| Scenario | Required Assertion | Fail = Auto-Reject |
| :--- | :--- | :--- |
| **Sidebar `240px`** | `scrollWidth <= clientWidth` across root, tablist, & 1-row Auto-Switch control pod; action buttons remain clickable (hit-test passes); email truncates with `text-overflow: ellipsis` + full-text tooltip. | Horizontal scrollbar on tablist/container, clipped action button, overlapping text. |
| **Sidebar `600px`** | Layout adapts cleanly without awkward stretched single-row clutter; restoring back to `240px` causes zero stale inline width artifacts. | Frozen/stale widths or broken reflow after resize roundtrip. |
| **Dark / Light / HC Dark / HC Light** | Zero hardcoded hex in computed custom styles; HC removes `box-shadow` and paints `contrastBorder`; `:focus-visible` shows solid `focusBorder` even while hovered/expanded. | Invisible border in HC, grey-on-grey unreadable text, focus lost under hover. |
| **Markdown & HTML Injection** | `locked+validation[test](https://evil.example)@gmail.com` renders strictly as literal text (`MarkdownString.isTrusted === false`, HTML escaped). | Executable link/script or broken Markdown table cell. |
| **30+ Accounts & Scroll Performance** | 2-Tab Sidebar Webview & QuickPick scroll through all 32 items without lag; virtualized lists scrolled end-to-end before asserting absence/presence. | Unbounded pill explosion or O(n²) DOM freeze. |
| **Concurrency & Disposal** | 5 rapid switch triggers invoke at most 1 active sidecar switch; open/close panel 10x leaves listener count flat; `deactivate()` leaves 0 active timers. | Duplicate concurrent `ag-switcher-core switch` calls or leaked listeners. |

---

## 3. Headless Chromium CDP & `@vscode/test-electron` + Playwright Evidence Trustworthiness

Follow `microsoft/vscode`'s `validate-ui-scenario` rules when automating UI/Extension tests:
1. **Assert DOM/ARIA/State, Never Screenshots Alone:** Screenshots illustrate findings; automated assertions MUST inspect real tree items, ARIA attributes, computed outlines, bounding boxes (`scrollWidth <= clientWidth`), and actual command outcomes.
2. **Verify Separate Signal:** Calling `executeCommand(...)` without error does not prove the state changed — assert the resulting `StatusBarItem` text/background, Sidebar Webview state, or sidecar invocation args.
3. **Scroll Virtualized Lists:** VS Code Trees, QuickPicks, and Settings render only viewport rows. Always scroll through the virtualized container before concluding an item is missing.
4. **Use Real Input for Focus & Hover:** Do not assume synthetic `.focus()` sets `:focus-visible` or `mousemove` activates `:hover` in Electron/Chromium; drive real keyboard `Tab`/`Arrow` and pointer events, and test pointer-to-keyboard transitions.
5. **Reproduce Before Fixing:** Record the failing stress assertion first (Red), apply the minimal fix, then prove it passes (Green).
6. **Report Unverified Gaps Explicitly:** Always separate:
   - `needs: human` (e.g., real Google OAuth browser sign-in, physical Windows/macOS Keyring prompt check, subjective Figma visual polish).
   - `needs: infrastructure` (e.g., missing Electron/Playwright binary or headless display in local shell).
