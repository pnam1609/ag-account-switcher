# Narrow-Sidebar Webview, Theme Parity & A11y Reference

Distilled from `microsoft/vscode/.github/skills/{ux-css-layout,ux-theming,accessibility}`, `pbakaus/impeccable/skill/reference/{distill,layout,adapt,harden,clarify,quieter,operate,critique-rubric}`, and `vercel-labs/agent-skills/web-design-guidelines`.

---

## 1. Narrow Sidebar Webview Architecture (`240px–360px`)

Only build a Webview when native APIs cannot satisfy the requirement. When a Webview exists in a Sidebar (`WebviewView`), design **narrow-first at `240px`**:

### 1.1 Hard Structural Rules
- **NO horizontal tablist scroll:** NEVER put `overflow-x: auto` on navigation tabs, filter bars, or action strips. Use a compact native `<select>` / dropdown, VS Code view title actions, or `<= 3` short stacked/wrapped controls.
- **Single-column linear flow:** stack vertically at `240px–360px`; only promote to 2-column grid via `@container (min-width: 480px)` if dragged to the bottom Panel or Editor area.
- **Info-block cap:** `<= 3–4` top-level sections/cards visible without scrolling. Flatten containers — never nest cards inside cards. Keep the `Accounts` tab Control Pod to a clean **1-row Auto-Switch pod** (`Auto-Switch` toggle + `≤ 5%` threshold dropdown + `Any` pool dropdown).
- **Action hierarchy:** `1` primary button + optional `More (⋯)` overflow menu (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Set Label…`, `Copy Refresh Token`, `Delete Account`). In the **Activity & Cost Explorer** header, place minimalist **`Export CSV`** and **`Export JSON`** ghost buttons alongside range chips (`24h`/`7d`/`30d`/`All`).
- **Large-vault filter (`>= 6` standbys) & Account Labels:** Render `#standbyFilterInput` (`Filter accounts…`, persisted via `vscode.getState()`, clearable on `Escape`/`×`) strictly when `standbyCards.length >= 6` (completely omitted for `1–5` standbys); display optional `<= 24`-char **Account Labels** (`antigravitySwitcher.accountLabels`) with muted email subtitle and strict `min-width: 0; ellipsis` truncation + XSS escaping at `240px`.
- **Telemetry vs. Detail split:** top summary strip displays wordless numeric KPIs (`C:85%`, `G:100%` with `font-variant-numeric: tabular-nums`); verbose client lists, timestamps, and error diagnostics live in `<details>/<summary>` or collapsible sections.

### 1.2 Mandatory CSS Overflow & Ellipsis Pattern
Every flex/grid row combining icons, truncatable text (emails/paths), and right-aligned badges/actions MUST use:

```css
.account-row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-height: 22px; /* VS Code standard tree/list density */
}
.account-row > .icon,
.account-row > .actions {
  flex-shrink: 0;
}
.account-row > .label {
  flex: 1 1 auto;
  min-width: 0;          /* CRITICAL: allows flex child to shrink */
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
```

- **Never** ship `text-overflow: ellipsis` without `overflow: hidden`, `white-space: nowrap`, AND `min-width: 0` on the flex/grid child.
- **Never** clip text without exposing the full untruncated value via accessible tooltip/hover or expandable detail.
- **Never** add `!important` to win CSS specificity wars (narrow exception: focus-outline suppression only where an explicit `:focus-visible` ring replaces it).
- **Avoid fixed pixel widths** on text containers (`w-24`) so long emails (`150+` chars) and translations (+30–40% expansion) never clip or overlap.

### 1.3 Dynamic Collection Hardening Pattern
When rendering dynamic arrays (`channels`, `active_on`, `models`, tags, client badges):
1. **Deduplicate** case-insensitively before rendering.
2. **Cap inline display** to `MAX_VISIBLE = 3` (or `4` max).
3. **Fold remainder** into a single `+N` interactive trigger (`<button aria-expanded="false">+N</button>`) that opens a Popover, `<dialog>`, or delegates to VS Code `QuickPick`.
4. **Never** clip overlays inside an `overflow: hidden` parent — use native Popover API, `<dialog>`, or `position: fixed` escaping the container.

---

## 2. VS Code Theme Token Map (Zero Raw Hex Literals)

Always map visual roles semantically — never match by current dark-mode hex appearance.

| Semantic Role | Extension Host (`vscode.ThemeColor`) | Webview CSS Variable (`--vscode-*`) |
| :--- | :--- | :--- |
| Sidebar / panel surface | *(inherited)* | `var(--vscode-sideBar-background)` |
| Elevated surface / card / tooltip | *(inherited)* | `var(--vscode-editorWidget-background)` |
| Primary text | `foreground` | `var(--vscode-foreground)` |
| Secondary / muted metadata | `descriptionForeground` | `var(--vscode-descriptionForeground)` |
| Subtle divider / border | `panel.border` | `var(--vscode-panel-border)` |
| Primary CTA button | *(native button)* | `var(--vscode-button-background)` / `var(--vscode-button-foreground)` |
| Primary CTA hover | *(native)* | `var(--vscode-button-hoverBackground)` |
| Secondary button | *(native)* | `var(--vscode-button-secondaryBackground)` / `var(--vscode-button-secondaryForeground)` |
| List row hover / active | *(native)* | `var(--vscode-list-hoverBackground)` / `var(--vscode-list-activeSelectionBackground)` |
| Active / Healthy status icon | `testing.iconPassed` | `var(--vscode-testing-iconPassed)` |
| Warning / Low quota | `list.warningForeground` / `statusBarItem.warningBackground` | `var(--vscode-editorWarning-foreground)` / `var(--vscode-inputValidation-warningBackground)` |
| Error / Banned / Blocked | `errorForeground` / `statusBarItem.errorBackground` | `var(--vscode-errorForeground)` / `var(--vscode-inputValidation-errorBackground)` |
| Badge | *(native)* | `var(--vscode-badge-background)` / `var(--vscode-badge-foreground)` |
| Keyboard focus ring | `focusBorder` | `var(--vscode-focusBorder)` |
| High Contrast borders | `contrastBorder` / `contrastActiveBorder` | `var(--vscode-contrastBorder)` / `var(--vscode-contrastActiveBorder)` |
| UI & Mono Typography | *(native)* | `var(--vscode-font-family)`, `var(--vscode-font-size)`, `var(--vscode-editor-font-family)` |

---

## 3. High Contrast & Interaction-State Contract

VS Code injects `body.vscode-light`, `body.vscode-dark`, `body.vscode-high-contrast`, and `body.vscode-high-contrast-light`.

| State | Normal Dark/Light | High Contrast (`.vscode-high-contrast*`) |
| :--- | :--- | :--- |
| Container edge | `1px solid var(--vscode-panel-border)` + optional subtle shadow | **Remove `box-shadow`**; `1px solid var(--vscode-contrastBorder)` |
| Pointer hover | `var(--vscode-list-hoverBackground)` | `1px dashed var(--vscode-contrastActiveBorder)` (actionable element only) |
| Keyboard `:focus-visible` | `1px solid var(--vscode-focusBorder)` (`outline-offset: -1px`) | `1px solid var(--vscode-focusBorder)` — **MUST win over hover & expanded** |
| Open / Expanded / Pressed | Selected/pressed surface fill | `1px solid var(--vscode-contrastActiveBorder)` (excluded when `:focus-visible`) |
| Disabled | Reduced contrast, no hover fill | No hover/active border; still keep focus ring if intentionally focusable |

```css
.control:not(:disabled, [aria-disabled="true"]):hover {
  background-color: var(--vscode-list-hoverBackground);
}
.control:focus-visible {
  outline: 1px solid var(--vscode-focusBorder);
  outline-offset: -1px;
}
body:is(.vscode-high-contrast, .vscode-high-contrast-light) .card {
  box-shadow: none;
  border: 1px solid var(--vscode-contrastBorder);
}
body:is(.vscode-high-contrast, .vscode-high-contrast-light)
  .control:not(:disabled, [aria-disabled="true"], :focus-visible, [aria-expanded="true"], [aria-pressed="true"]):hover {
  outline: 1px dashed var(--vscode-contrastActiveBorder);
}
body:is(.vscode-high-contrast, .vscode-high-contrast-light)
  .control:not(:disabled, [aria-disabled="true"], :focus-visible):is([aria-expanded="true"], [aria-pressed="true"]) {
  outline: 1px solid var(--vscode-contrastActiveBorder);
}
```

---

## 4. Accessibility, Motion & Operate-Mode Polish Checklist

- **Semantics:** `<button type="button">` for actions, `<a>` for links, `<details>/<summary>` for native disclosures (style via `details[open] > summary`, do not duplicate `aria-expanded` on `<summary>`).
- **ARIA:** `aria-label` on icon-only controls; `aria-hidden="true"` on decorative Codicons; `aria-live="polite"` for quota refresh/switch status; `role="alert"` ONLY for urgent failures; `spellCheck="false"` on email/OAuth URL inputs; never block `onPaste`.
- **Motion:** Transitions `150–250ms` on `transform`/`opacity` only (never `transition: all`); disable/reduce under `@media (prefers-reduced-motion: reduce)` and `body.vscode-reduce-motion`. No page-load reveal choreography in an Operate tool.
- **Locale & Formatting:** Use `Intl.DateTimeFormat` / `Intl.NumberFormat`; use `font-variant-numeric: tabular-nums` on quota percentages and countdowns; use `…` (ellipsis character) for loading labels; wrap emails/CLI commands (`agy`, `ide`) with `translate="no"` if HTML-rendered.
- **Pre-Ship Critique Pass (Personas: Power User `Alex`, Screen-Reader User `Sam`, Stress Tester `Riley`):**
  1. Can `Alex` switch accounts in `<= 2` keystrokes/clicks without reading prose?
  2. Can `Sam` navigate, inspect quotas, switch, and dismiss using keyboard + screen reader alone across Dark/Light/HC?
  3. Does `Riley`'s 240px sidebar + 150-char email + 30 duplicate items + offline/error state hold without clipping, overlap, or silent failure?
