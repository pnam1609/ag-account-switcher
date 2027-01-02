import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

function seedThreeStandardAccounts() {
  const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
  return [
    {
      id: 'acc-alpha',
      email: alpha.email,
      refreshToken: alpha.refreshToken,
      tier: alpha.tier,
      gemini5h: alpha.gemini5h,
      gemini7d: alpha.gemini7d,
      claude5h: alpha.claude5h,
      claude7d: alpha.claude7d,
    },
    {
      id: 'acc-beta',
      email: beta.email,
      refreshToken: beta.refreshToken,
      tier: beta.tier,
      gemini5h: beta.gemini5h,
      gemini7d: beta.gemini7d,
      claude5h: beta.claude5h,
      claude7d: beta.claude7d,
    },
    {
      id: 'acc-gamma',
      email: gamma.email,
      refreshToken: gamma.refreshToken,
      tier: gamma.tier,
      gemini5h: gamma.gemini5h,
      gemini7d: gamma.gemini7d,
      claude5h: gamma.claude5h,
      claude7d: gamma.claude7d,
    },
  ];
}

e2e.describe('02 — Manual Switch Across Sidebar, Status Bar QuickPick, Card [⋯] Menu & SQLite Safety', () => {
  e2e('switches active account when clicking Standby [⇄] swap button in Sidebar HTML', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    const betaStandbySwap = sidebar.locator(
      '.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]',
    );
    await expect(betaStandbySwap).toBeVisible();
    await betaStandbySwap.click();

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: 86% · 7d: 91%' }).first(),
    ).toBeVisible();

    const diskAccounts = JSON.parse(
      fs.readFileSync(
        path.join(wb.sandboxRoot, 'home', '.gemini', 'google_accounts.json'),
        'utf8',
      ),
    ) as { active?: string };
    expect(diskAccounts.active).toBe(beta.email);

    const keyringFiles = fs.readdirSync(path.join(wb.sandboxRoot, 'keyring'));
    expect(keyringFiles.length).toBeGreaterThanOrEqual(2);
    await wb.saveEvidenceScreenshot('02-sidebar-swap-completed');
  });

  e2e('opens native QuickPick on Status Bar click, pins Active first, sorts Standby by pool quota, treats active-healthy Enter as no-op, and switches', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    // Seed with Gamma (G 44% / C 35%) active; under default autoSwitchPool="any",
    // Standby Beta (min(86, 89) = 86%) sorts above Alpha (min(92, 64) = 64%).
    await wb.seedAccounts(seedThreeStandardAccounts(), gamma.email);

    const statusBar = page.locator('.statusbar-item').filter({ hasText: '5h: 44% · 7d: 76%' }).first();
    await expect(statusBar).toBeVisible();
    await statusBar.click();

    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();

    const rowTexts = await qpWidget.locator('.quick-input-list .monaco-list-row').allTextContents();
    const gammaIdx = rowTexts.findIndex((t) => t.includes(gamma.email));
    const betaIdx = rowTexts.findIndex((t) => t.includes(beta.email));
    const alphaIdx = rowTexts.findIndex((t) => t.includes(alpha.email));

    expect(gammaIdx).toBeGreaterThanOrEqual(0);
    expect(betaIdx).toBeGreaterThan(gammaIdx);
    expect(alphaIdx).toBeGreaterThan(betaIdx);

    // Clicking already-active healthy Gamma closes QuickPick cleanly without switching
    await qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: gamma.email })
      .first()
      .click();
    await expect(qpWidget).toBeHidden();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(gamma.email);

    // Re-open QuickPick and select Beta -> switches cleanly
    await statusBar.click();
    await expect(qpWidget).toBeVisible();
    await qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: beta.email })
      .first()
      .click();

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: 86% · 7d: 91%' }).first(),
    ).toBeVisible();
  });

  e2e('suppresses in-webview right-click context menu and opens Add OAuth Channel… picker from card [⋯] overflow menu', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);

    // 1. Verify default Cut/Copy/Paste context menu suppression lives on <body>, NOT account cards,
    //    and right-click `contextmenu` events inside the Webview are defaultPrevented.
    const bodyCtxRaw = await sidebar.locator('body').getAttribute('data-vscode-context');
    expect(bodyCtxRaw).toBeTruthy();
    const bodyCtx = JSON.parse(bodyCtxRaw!) as { preventDefaultContextMenuItems?: boolean };
    expect(bodyCtx.preventDefaultContextMenuItems).toBe(true);

    const cardCtxCount = await sidebar.locator('#app [data-vscode-context]').count();
    expect(cardCtxCount).toBe(0);

    const prevented = await sidebar
      .locator('.standby-card[data-account-id="acc-beta"]')
      .evaluate((el) => {
        const evt = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
        el.dispatchEvent(evt);
        return evt.defaultPrevented;
      });
    expect(prevented).toBe(true);

    // 2. Open Standby `[⋯]` overflow menu -> verify `Add OAuth Channel` + `Unified 2.40+ · Enterprise` sublabel -> click -> verify 3-channel QuickPick opens
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="toggle-card-menu"]')
      .click();
    const channelMenuItem = sidebar.locator(
      '.standby-card[data-account-id="acc-beta"] [data-action="add-account-channel"]',
    );
    await expect(channelMenuItem.locator('.card-menu-title')).toHaveText('Add OAuth Channel');
    await expect(channelMenuItem.locator('.card-menu-sub')).toHaveText('Unified 2.40+ · Enterprise');
    await channelMenuItem.click();

    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    await expect(qpWidget.locator('.quick-input-list .monaco-list-row')).toHaveCount(3);
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({
        hasText: 'Antigravity Unified (Personal, 2.40+)',
      }),
    ).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(qpWidget).toBeHidden();

    // 3. Open Standby Gamma `[⋯]` card menu and immediately click Standby Beta's `[⇄]` swap button
    //    in 1 click: DOM-preserving close must dismiss the menu without swallowing the switch click.
    await sidebar
      .locator('.standby-card[data-account-id="acc-gamma"] [data-action="toggle-card-menu"]')
      .click();
    await expect(sidebar.locator('#card-menu-acc-gamma')).toBeVisible();
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
  });

  e2e('synchronizes all clients together including sandboxed WSL credentials when active', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);
    wb.writeRuntimeState({
      ide_running: false,
      classic_running: false,
      agy_cli_active: false,
      wsl_active_distro: 'Ubuntu-24.04',
    });

    await wb.executeCommand('antigravitySwitcher.switchAccount', {
      accountId: 'acc-beta',
    });

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    const wslAccountsPath = path.join(
      wb.sandboxRoot,
      'wsl-home',
      '.gemini',
      'google_accounts.json',
    );
    expect(fs.existsSync(wslAccountsPath)).toBe(true);
    const wslDoc = JSON.parse(fs.readFileSync(wslAccountsPath, 'utf8')) as { active?: string };
    expect(wslDoc.active).toBe(beta.email);
  });

  e2e('enforces offline-only state.vscdb invariant: mutates stopped Desktop DB + backup while leaving running IDE DB untouched', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts().slice(0, 2), alpha.email);

    const desktopDbPath = path.join(
      wb.sandboxRoot,
      'appdata',
      'Antigravity',
      'User',
      'globalStorage',
      'state.vscdb',
    );
    const ideDbPath = path.join(
      wb.sandboxRoot,
      'appdata',
      'Antigravity IDE',
      'User',
      'globalStorage',
      'state.vscdb',
    );
    fs.mkdirSync(path.dirname(desktopDbPath), { recursive: true });
    fs.mkdirSync(path.dirname(ideDbPath), { recursive: true });
    fs.writeFileSync(desktopDbPath, '');
    fs.writeFileSync(ideDbPath, '');

    // Step 1: Both clients stopped -> initialize authentic SQLite ItemTable rows for Alpha via bundled rusqlite
    wb.writeRuntimeState({ ide_running: false, classic_running: false, agy_cli_active: false });
    wb.invokeCoreCliJson(['switch', '--id', 'acc-alpha']);
    fs.rmSync(`${desktopDbPath}.backup`, { force: true });
    fs.rmSync(`${ideDbPath}.backup`, { force: true });

    const ideBytesBefore = fs.readFileSync(ideDbPath);
    expect(ideBytesBefore.subarray(0, 15).toString('utf8')).toBe('SQLite format 3');
    expect(ideBytesBefore.toString('latin1')).toContain(alpha.email);

    // Step 2: Mark IDE running & Desktop stopped -> click Standby [⇄] in Sidebar to switch to Beta
    wb.writeRuntimeState({ ide_running: true, classic_running: false, agy_cli_active: false });
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    // Running IDE state.vscdb MUST remain byte-for-byte identical (zero live SQLite corruption)
    const ideBytesAfter = fs.readFileSync(ideDbPath);
    expect(Buffer.compare(ideBytesBefore, ideBytesAfter)).toBe(0);
    expect(fs.existsSync(`${ideDbPath}.backup`)).toBe(false);

    // Stopped Desktop state.vscdb MUST be transactionally updated to Beta with a pre-mutation .vscdb.backup
    expect(fs.existsSync(`${desktopDbPath}.backup`)).toBe(true);
    expect(fs.readFileSync(`${desktopDbPath}.backup`).toString('latin1')).toContain(alpha.email);
    expect(fs.readFileSync(desktopDbPath).toString('latin1')).toContain(beta.email);
  });

  e2e('handles Standby [⋯] & QuickPick inline [🔑] token copy, keyboard tab navigation, rapid-click single-flight guard, and running classic Desktop hot_switch', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);

    // 1. Open Standby Card `[⋯]` overflow menu -> click Copy Refresh Token -> copies Beta's refresh token to sandbox clipboard
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="toggle-card-menu"]')
      .click();
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="copy-account-token"]')
      .click();
    await expect.poll(() => wb.readSandboxClipboard()).toBe(beta.refreshToken);

    // 2. Open QuickPick -> click inline `[🔑]` item button on Gamma's row, then click QuickPick header `[⚙]` Settings button
    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();

    const gammaRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: gamma.email })
      .first();
    await gammaRow.hover();
    await gammaRow.locator('.action-label, .monaco-action-bar .action-item').first().click();
    await expect.poll(() => wb.readSandboxClipboard()).toBe(gamma.refreshToken);

    // Inline item action finishes & closes QuickPick; re-open QuickPick to test header `[⚙]` Settings button
    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    await expect(qpWidget).toBeVisible();
    await qpWidget.locator('[aria-label="Open Switcher Settings"]').click();
    await expect(page.locator('.settings-editor')).toBeVisible();

    // 3. Keyboard tab navigation (`ArrowRight` -> Activity, `ArrowLeft` -> Accounts)
    const accountsTab = sidebar.locator('#tab-btn-accounts');
    await accountsTab.focus();
    await accountsTab.press('ArrowRight');
    await expect(sidebar.locator('#tab-btn-activity')).toHaveAttribute('aria-selected', 'true');
    await sidebar.locator('#tab-btn-activity').press('ArrowLeft');
    await expect(accountsTab).toHaveAttribute('aria-selected', 'true');

    // 4. Running `classic` Desktop (`classic_running: true`):
    //    leaves running Desktop `state.vscdb` untouched in RAM (`hot_switch`) while syncing all clients incl. WSL
    const desktopDbPath = path.join(
      wb.sandboxRoot,
      'appdata',
      'Antigravity',
      'User',
      'globalStorage',
      'state.vscdb',
    );
    fs.mkdirSync(path.dirname(desktopDbPath), { recursive: true });
    fs.writeFileSync(desktopDbPath, 'LIVE_DESKTOP_RAM_DB_DO_NOT_TOUCH', 'utf8');
    wb.writeRuntimeState({
      ide_running: true,
      classic_running: true,
      classic_ls_pids: [88_123],
      agy_cli_active: false,
      wsl_active_distro: 'Ubuntu-24.04',
    });

    await wb.executeCommand('antigravitySwitcher.switchAccount', {
      accountId: 'acc-beta',
    });

    expect(fs.readFileSync(desktopDbPath, 'utf8')).toBe('LIVE_DESKTOP_RAM_DB_DO_NOT_TOUCH');
    expect(
      fs.existsSync(path.join(wb.sandboxRoot, 'wsl-home', '.gemini', 'google_accounts.json')),
    ).toBe(true);

    // 5. Rapid 4x double-click on Standby `[⇄]` -> single-flight `isBusy` guard prevents racing crashes
    const gammaSwap = sidebar.locator(
      '.standby-card[data-account-id="acc-gamma"] [data-action="switch-account"]',
    );
    await Promise.all([
      gammaSwap.click().catch(() => undefined),
      wb.executeCommand('antigravitySwitcher.switchAccount', { accountId: 'acc-gamma' }),
      wb.executeCommand('antigravitySwitcher.switchAccount', { accountId: 'acc-gamma' }),
    ]);
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(gamma.email);
  });

  e2e('handles QuickPick inline [🗑] delete button and argumentless Command Palette copy/delete pickers', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);

    const qpWidget = page.locator('.quick-input-widget');
    const dialog = page.locator('.monaco-dialog-box');

    // 1. Open QuickPick -> hover Gamma row -> click inline `$(trash)` Delete Account button -> confirm modal
    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    await expect(qpWidget).toBeVisible();
    const gammaRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: gamma.email })
      .first();
    await gammaRow.hover();
    const deleteBtn = gammaRow
      .locator(
        '.monaco-action-bar .action-label[aria-label="Delete Account"], .monaco-action-bar .action-label[title="Delete Account"]',
      )
      .first();
    await expect(deleteBtn).toBeVisible();
    await deleteBtn.click();

    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText(gamma.email);
    await dialog.locator('.monaco-button').filter({ hasText: /^Delete$/ }).click();
    await expect(sidebar.locator('[data-account-id="acc-gamma"]')).toHaveCount(0);

    // 2. Argumentless Command Palette `copyAccountToken` opens QuickPick -> select Beta -> copies refresh token
    const cpCopyPromise = wb.executeCommand('antigravitySwitcher.copyAccountToken');
    await expect(qpWidget).toBeVisible();
    await qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: beta.email })
      .first()
      .click();
    await cpCopyPromise;
    await expect.poll(() => wb.readSandboxClipboard()).toBe(beta.refreshToken);

    // 3. Argumentless Command Palette `removeAccount` on ACTIVE Alpha -> modal names fallback Beta -> auto-switches to Beta
    const cpRemovePromise = wb.executeCommand('antigravitySwitcher.removeAccount');
    await expect(qpWidget).toBeVisible();
    await qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: alpha.email })
      .first()
      .click();

    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText(alpha.email);
    await expect(dialog).toContainText(beta.email);
    await dialog.locator('.monaco-button').filter({ hasText: /^Delete$/ }).click();
    await cpRemovePromise;
    await expect(sidebar.locator('[data-account-id="acc-alpha"]')).toHaveCount(0);
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
  });

  e2e('supports [⋯] -> Set Label… in Sidebar & QuickPick, 1-keystroke switchNextHealthy, and redacted copyDiagnostics', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedThreeStandardAccounts(), alpha.email);

    // 1. Open Beta's [⋯] overflow menu -> click Set Label… -> submit "Work Main"
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="toggle-card-menu"]')
      .click();
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="set-account-label"]')
      .click();

    const inputBox = page.locator('.quick-input-widget input.input');
    await expect(inputBox).toBeVisible();
    await inputBox.fill('Work Main');
    await page.keyboard.press('Enter');

    await expect(
      sidebar.locator('.standby-card[data-account-id="acc-beta"] .acct-label'),
    ).toHaveText('Work Main');
    await expect(
      sidebar.locator('.standby-card[data-account-id="acc-beta"] .acct-email'),
    ).toHaveText(beta.email);

    // 2. Verify QuickPick shows "Work Main · <beta.email>" and Claude reset countdown
    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const betaQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: `Work Main · ${beta.email}` })
      .first();
    await expect(betaQpRow).toBeVisible();
    await expect(betaQpRow).toContainText('Claude 5h:');
    await page.keyboard.press('Escape');
    await expect(qpWidget).toBeHidden();

    // 3. 1-keystroke switchNextHealthy rotates from Alpha to top healthy standby Beta (min(86,89)=86% > Gamma 35%)
    await wb.executeCommand('antigravitySwitcher.switchNextHealthy');
    await expect(sidebar.locator('.hero-card .hero-label')).toHaveText('Work Main');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    // 4. copyDiagnostics writes strictly redacted Markdown report to sandbox clipboard with zero emails/tokens
    await wb.executeCommand('antigravitySwitcher.copyDiagnostics');
    await expect
      .poll(() => wb.readSandboxClipboard())
      .toContain('AG Account Switcher — Redacted Diagnostic Report');
    const report = wb.readSandboxClipboard();
    expect(report).toContain('total=3, healthy=3, blocked=0');
    expect(report).toContain('statusBarPool=auto');
    for (const acc of [alpha, beta, gamma]) {
      expect(report).not.toContain(acc.email);
      expect(report).not.toContain(acc.refreshToken);
    }
    expect(report).not.toMatch(/ya29\.[A-Za-z0-9._-]{6,}/);
    expect(report).not.toMatch(/1\/\/[A-Za-z0-9._-]{6,}/);
  });

  e2e('persists subscription_tier_id from empty paidTier loadCodeAssist payload with Plus parity across Standby, QuickPick, Command Palette, Hero & Hover (and clears stale ID on downgrade)', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    const plusEmail = 'plus.starter@gmail.com';
    const plusRefresh = '1//0gE2EPlusRefreshTokenGoogleAIPlus44444444444';

    // Seed Alpha (Ultra, active) + Plus (standby, authentic Google AI Plus payload:
    // `paidTier: {}` + `currentTier: { id: "g1-plus-tier", name: "Antigravity Starter Quota" }`).
    // Archive omits subscription_tier_id; `seedAccounts` runs `refreshAll` -> compiled Rust sidecar
    // queries `MockGoogleCloudServer /v1internal:loadCodeAssist` and persists `g1-plus-tier`.
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          tierId: 'g1-ultra-tier',
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
          claude5h: alpha.claude5h,
          claude7d: alpha.claude7d,
        },
        {
          id: 'acc-plus',
          email: plusEmail,
          refreshToken: plusRefresh,
          tier: 'Antigravity Starter Quota',
          tierId: 'g1-plus-tier',
          emptyPaidTier: true,
          gemini5h: 0.94,
          gemini7d: 0.96,
          claude5h: 0.88,
          claude7d: 0.92,
        },
      ],
      alpha.email,
    );

    // 1. Standby Card in real Sidebar Webview renders `Plus` badge (NOT `Free`)
    const standbyPlusBadge = sidebar.locator(
      '.standby-card[data-account-id="acc-plus"] .tier-pill.tier-plus',
    );
    await expect(standbyPlusBadge).toBeVisible();
    await expect(standbyPlusBadge).toHaveText('Plus');

    // 2. Native Status Bar QuickPick displays `Plus` on standby row
    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const plusQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: plusEmail })
      .first();
    await expect(plusQpRow).toBeVisible();
    await expect(plusQpRow).toContainText('Plus · G 94% / 96%');
    await page.keyboard.press('Escape');
    await expect(qpWidget).toBeHidden();

    // 3. Argumentless Command Palette picker (`copyAccountToken`) displays `Plus · Standby`
    const cpPickPromise = wb.executeCommand('antigravitySwitcher.copyAccountToken');
    await expect(qpWidget).toBeVisible();
    const plusCpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: plusEmail })
      .first();
    await expect(plusCpRow).toContainText('Plus · Standby');
    await page.keyboard.press('Escape');
    await cpPickPromise;
    await expect(qpWidget).toBeHidden();

    // 4. Switch to Plus account -> Hero Card AND Status Bar Hover SVG both display `Plus`
    await sidebar
      .locator('.standby-card[data-account-id="acc-plus"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(plusEmail);
    await expect(sidebar.locator('.hero-card .tier-pill.tier-plus')).toHaveText('Plus');

    const plusStatusBar = page
      .locator('.statusbar-item')
      .filter({ hasText: '5h: 94% · 7d: 96%' })
      .first();
    await expect(plusStatusBar).toBeVisible();
    const plusHover = await wb.readStatusBarHoverSvg(plusStatusBar);
    expect(plusHover.svg).toContain('>Plus<');

    // 5. Downgrade upstream payload to `free-tier` + Refresh Quotas -> stale `g1-plus-tier` clears
    //    atomically so Hero Card and QuickPick both switch cleanly to `Free`
    wb.mockGoogle.updateQuotaByEmail(plusEmail, {
      tier: 'Antigravity Starter Quota',
      tierId: 'free-tier',
      emptyPaidTier: true,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .tier-pill.tier-free')).toHaveText('Free');

    void wb.executeCommand('antigravitySwitcher.openQuickPick');
    await expect(qpWidget).toBeVisible();
    const downgradedQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: plusEmail })
      .first();
    await expect(downgradedQpRow).toContainText('Free · G 94% / 96%');
    await page.keyboard.press('Escape');
    await expect(qpWidget).toBeHidden();
  });
});
