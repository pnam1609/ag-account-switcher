import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

e2e.describe('10 — Interactive OAuth PKCE, Multi-Channel Grants, VLT-004 Keyring Nulling, Backup Dialogs & Settings/Watcher', () => {
  e2e('completes interactive OAuth PKCE via [data-action="add-account"] loopback AND Remote/SSH Copy Auth URL + Paste Callback URL', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;

    // 1. Browser Loopback OAuth PKCE via Empty-State `[data-action="add-account"]` click (`addAccountOAuth` -> `standard`)
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(alpha.refreshToken);
    await expect(sidebar.locator('.empty-state')).toBeVisible();
    await sidebar.locator('.empty-state [data-action="add-account"]').click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const browserAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;

    // Exercise Remote/SSH `Copy Auth URL` toast action before completing loopback callback
    const copyUrlBtn = page
      .locator('.notification-list-item')
      .filter({ hasText: 'Running over Remote/SSH?' })
      .locator('a.monaco-button, .monaco-button')
      .filter({ hasText: 'Copy Auth URL' })
      .first();
    if (!(await copyUrlBtn.isVisible().catch(() => false))) {
      await wb.executeCommand('notifications.showList').catch(() => undefined);
    }
    if (!(await copyUrlBtn.isVisible().catch(() => false))) {
      await page.locator('#status\\.notifications').click().catch(() => undefined);
    }
    await expect(copyUrlBtn).toBeVisible();
    await copyUrlBtn.click();
    await expect.poll(() => wb.readSandboxClipboard()).toBe(browserAuthUrl);

    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(browserAuthUrl);
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // 2. Remote/SSH manual callback flow via `addAccountOAuth` -> `Paste Callback URL`
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(beta.refreshToken);
    void wb.executeCommand('antigravitySwitcher.addAccountOAuth');

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const sshAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;

    // Ensure Remote/SSH toast is visible (`notifications.showList` / statusbar bell never toggles closed)
    const pasteBtn = page
      .locator('.notification-list-item')
      .filter({ hasText: 'Running over Remote/SSH?' })
      .locator('a.monaco-button, .monaco-button')
      .filter({ hasText: 'Paste Callback URL' })
      .first();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    if (!(await pasteBtn.isVisible().catch(() => false))) {
      await page.locator('#status\\.notifications').click();
    }
    await expect(pasteBtn).toBeVisible();
    await pasteBtn.click();

    const callbackInput = page.locator('.quick-input-widget input.input');
    await expect(callbackInput).toBeVisible();
    const manualCallbackUrl = wb.mockGoogle.mintManualCallbackUrl(sshAuthUrl);
    await callbackInput.fill(manualCallbackUrl);
    await callbackInput.press('Enter');

    await expect(sidebar.locator('.standby-card')).toHaveCount(1);
    await expect(sidebar.locator('.standby-card .acct-email')).toHaveText(beta.email);
  });

  e2e('prompts EMAIL_REQUIRED when token userinfo omits email, attaches multi-channel grant via addAccountChannel, and enforces VLT-004 Keyring cross-slot nulling', async ({
    wb,
    page,
    sidebar,
  }) => {
    const noEmailToken = '1//0gE2EUnifiedNoEmailRefreshToken999999999999';
    const resolvedEmail = 'unified.only@corp.example';
    wb.mockGoogle.registerAccount({
      refreshToken: noEmailToken,
      email: resolvedEmail,
      name: 'Unified Only Engineer',
      tier: 'Google AI Ultra',
      projectId: 'proj-unified-only',
      gemini5h: 0.91,
      gemini7d: 0.89,
      claude5h: 0.82,
      claude7d: 0.8,
      omitUserInfoEmail: true,
    });

    const stdOnlyToken = '1//0gE2EStandardOnlyRefreshToken8888888888888';
    const stdEmail = 'standard.only@corp.example';
    wb.mockGoogle.registerAccount({
      refreshToken: stdOnlyToken,
      email: stdEmail,
      name: 'Standard Only Engineer',
      tier: 'Google AI Pro',
      projectId: 'proj-std-only',
      gemini5h: 0.76,
      gemini7d: 0.81,
      claude5h: 0.74,
      claude7d: 0.79,
    });

    // 1. Trigger `addAccountByToken` with Unified token lacking email -> exercises 2nd EMAIL_REQUIRED InputBox!
    void wb.executeCommand('antigravitySwitcher.addAccountByToken');
    const tokenInput = page.locator('.quick-input-widget input.input');
    await expect(tokenInput).toBeVisible();
    await tokenInput.fill(noEmailToken);
    await tokenInput.press('Enter');

    // Wait for 2nd InputBox ("Account Email Required")
    await expect(page.locator('.quick-input-title')).toContainText('Account Email Required');
    await tokenInput.fill(resolvedEmail);
    // Allow subsequent quota refresh to see email once user supplies it
    wb.mockGoogle.updateQuotaByEmail(resolvedEmail, { omitUserInfoEmail: false });
    await tokenInput.press('Enter');

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(resolvedEmail);

    // 2. Seed a Standard-only account and switch Unified -> Standard -> Unified to verify VLT-004 `.wire` slot nulling
    //    AND all 4 `*-unified-session` markers across BOTH Host (`home/.gemini`) and WSL (`wsl-home/.gemini`)!
    const UNIFIED_MARKERS = [
      'antigravity-unified-session',
      'jetski-standalone-oauth-token-unified-session',
      path.join('antigravity', 'antigravity-oauth-token-unified-session'),
      path.join('antigravity-cli', 'antigravity-oauth-token-unified-session'),
    ];
    await wb.seedAccounts(
      [
        {
          id: 'acc-std-only',
          email: stdEmail,
          preferredTrack: 'standard',
          refreshToken: stdOnlyToken,
          gemini5h: 0.76,
          gemini7d: 0.81,
        },
      ],
      resolvedEmail,
    );

    // Switch via Sidebar UI to Unified account so Host + WSL receive all 4 `*-unified-session` markers
    const listedBeforeMarkers = wb.invokeCoreCliJson<{
      accounts: Array<{ id: string; email: string }>;
    }>(['list']);
    const unifiedAccId = listedBeforeMarkers.accounts.find((a) => a.email === resolvedEmail)!.id;
    await sidebar
      .locator('.standby-card[data-account-id="acc-std-only"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(stdEmail);

    // Standard-only active: Unified wire slot is nulled AND all 4 `*-unified-session` markers are deleted on Host + WSL
    const unifiedWireWhenStdActive = wb.readKeyringWire(
      'gemini:antigravity-unified',
      'antigravity-unified',
    );
    const unifiedFallbackFile = fs.readFileSync(
      path.join(wb.sandboxRoot, 'home', '.gemini', 'jetski-standalone-oauth-token-unified'),
      'utf8',
    );
    expect(JSON.parse(unifiedFallbackFile).token).toBeNull();
    if (unifiedWireWhenStdActive) {
      expect(unifiedWireWhenStdActive).toContain('"token":null');
    }
    for (const rel of UNIFIED_MARKERS) {
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'home', '.gemini', rel))).toBe(false);
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'wsl-home', '.gemini', rel))).toBe(false);
    }

    // Switch to Unified-only account -> all 4 `*-unified-session` markers MUST be created on BOTH Host and WSL!
    await sidebar
      .locator(`.standby-card[data-account-id="${unifiedAccId}"] [data-action="switch-account"]`)
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(resolvedEmail);
    for (const rel of UNIFIED_MARKERS) {
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'home', '.gemini', rel))).toBe(true);
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'wsl-home', '.gemini', rel))).toBe(true);
    }

    // Switch back to Standard-only -> all 4 markers deleted again on Host + WSL!
    await sidebar
      .locator('.standby-card[data-account-id="acc-std-only"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(stdEmail);
    for (const rel of UNIFIED_MARKERS) {
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'home', '.gemini', rel))).toBe(false);
      expect(fs.existsSync(path.join(wb.sandboxRoot, 'wsl-home', '.gemini', rel))).toBe(false);
    }

    // 3. Attach secondary Enterprise/GCP channel onto `acc-std-only` via real `addAccountChannel` command
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(stdOnlyToken);
    const addChannelPromise = wb.executeCommand('antigravitySwitcher.addAccountChannel', {
      accountId: 'acc-std-only',
    });
    const gcpRow = page
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: 'Google Cloud / Vertex AI (Enterprise)' })
      .first();
    await expect(gcpRow).toBeVisible();
    await gcpRow.click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const gcpAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(gcpAuthUrl);
    await addChannelPromise;

    // Confirm zero duplicate profiles were created and `acc-std-only` now owns both `standard` + `gcp` channels
    const listed = wb.invokeCoreCliJson<{ accounts: Array<{ id: string; channels: string[] }> }>([
      'list',
    ]);
    const merged = listed.accounts.find((a) => a.id === 'acc-std-only');
    expect(merged?.channels).toEqual(expect.arrayContaining(['standard', 'gcp']));

    // 4. Argumentless Command Palette `addAccountChannel` flow: picks account via QuickPick, then channel,
    //    attaching `standard` onto `unifiedAccId` without duplicating profiles.
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(noEmailToken);
    const cpAddChannelPromise = wb.executeCommand('antigravitySwitcher.addAccountChannel');
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    await qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: resolvedEmail })
      .first()
      .click();

    const stdChannelRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: 'Antigravity Standard (IDE / CLI)' })
      .first();
    await expect(stdChannelRow).toBeVisible();
    await stdChannelRow.click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const stdAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(stdAuthUrl);
    await cpAddChannelPromise;

    const listedAfterCp = wb.invokeCoreCliJson<{
      accounts: Array<{ id: string; channels: string[] }>;
    }>(['list']);
    expect(listedAfterCp.accounts).toHaveLength(2);
    const mergedUnified = listedAfterCp.accounts.find((a) => a.id === unifiedAccId);
    expect(mergedUnified?.channels).toEqual(expect.arrayContaining(['unified', 'standard']));
  });

  e2e('drives passphrase-encrypted exportBackup & importBackup through VS Code QuickInput, verifies zero plaintext tokens & wrong-passphrase safety, tests modal Remove Cancel vs Delete, and preserves legacy v2 restore', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.86,
          gemini7d: 0.91,
        },
      ],
      alpha.email,
    );

    const submitSimpleFileDialog = async (targetPath: string, expectClose = true) => {
      const widget = page.locator('.quick-input-widget');
      const input = widget.locator('input.input');
      await expect(input).toBeVisible({ timeout: 10_000 });
      // Wait for VS Code SimpleFileDialog to populate its initial default path so async init never overwrites fill()
      await expect
        .poll(async () => (await input.inputValue()).trim().length, { timeout: 5_000 })
        .toBeGreaterThan(0);
      await input.fill(targetPath);
      await expect(input).toHaveValue(targetPath);
      const okBtn = widget
        .locator('.quick-input-action .monaco-button')
        .filter({ hasText: /^OK$/ })
        .first();
      if (await okBtn.isVisible().catch(() => false)) {
        await okBtn.click();
      } else {
        await input.press('Enter');
      }
      if (expectClose) {
        const closedFirstTry = await widget
          .waitFor({ state: 'hidden', timeout: 2_500 })
          .then(() => true)
          .catch(() => false);
        if (!closedFirstTry && (await input.isVisible().catch(() => false))) {
          await input.fill(targetPath);
          await input.press('Enter');
        }
        await expect(widget).toBeHidden({ timeout: 8_000 });
      }
    };

    const widget = page.locator('.quick-input-widget');
    const quickInput = widget.locator('input.input');
    const quickTitle = widget.locator('.quick-input-title');
    const quickMsg = widget.locator('.quick-input-message');

    // 1. Real `antigravitySwitcher.exportBackup` via VS Code SimpleFileDialog + Argon2id passphrase InputBoxes
    const exportedPath = path.join(wb.sandboxRoot, 'ui-command-backup.json');
    const backupPass = 'E2E-Argon2id-Passphrase!2027';
    const exportPromise = wb.executeCommand('antigravitySwitcher.exportBackup');
    await submitSimpleFileDialog(exportedPath, false);

    // 1a. Live validateInput rejects < 8 character passphrases before allowing Enter
    await expect(quickTitle).toContainText('Encrypt Account Backup', { timeout: 10_000 });
    await quickInput.fill('short7!');
    await expect(quickMsg).toContainText('at least 8 characters');
    await quickInput.press('Enter');
    await expect(quickTitle).toContainText('Encrypt Account Backup');

    // 1b. Enter strong passphrase -> Confirm Backup Passphrase rejects mismatch, then accepts match
    await quickInput.fill(backupPass);
    await quickInput.press('Enter');

    await expect(quickTitle).toContainText('Confirm Backup Passphrase', { timeout: 10_000 });
    await quickInput.fill('DifferentPassphrase!');
    await expect(quickMsg).toContainText('Passphrases do not match');
    await quickInput.fill(backupPass);
    await quickInput.press('Enter');
    await exportPromise;

    expect(fs.existsSync(exportedPath)).toBe(true);
    const exportedRaw = fs.readFileSync(exportedPath, 'utf8');
    expect(exportedRaw).toContain('ag-account-switcher-archive-v3-encrypted');
    expect(exportedRaw).toContain('agsv3p:');
    expect(exportedRaw).not.toContain(alpha.refreshToken);
    expect(exportedRaw).not.toContain(beta.refreshToken);
    expect(exportedRaw).not.toContain('1//');
    expect(exportedRaw).not.toContain('ya29.');
    expect(exportedRaw).not.toContain(alpha.email);

    // 2. Modal `removeAccount` on ACTIVE account: names fallback Beta, Cancel keeps Alpha, 'Delete' deletes Alpha & auto-switches to Beta
    const cancelRemovePromise = wb.executeCommand('antigravitySwitcher.removeAccount', {
      accountId: 'acc-alpha',
    });
    const modal = page.locator('.monaco-dialog-box');
    await expect(modal).toBeVisible();
    await expect(modal).toContainText(alpha.email);
    await expect(modal).toContainText(beta.email);
    await modal.locator('.monaco-button').filter({ hasText: /Cancel/i }).click();
    await cancelRemovePromise;
    await expect(sidebar.locator('[data-account-id="acc-alpha"]')).toHaveCount(1);

    const confirmRemovePromise = wb.executeCommand('antigravitySwitcher.removeAccount', {
      accountId: 'acc-alpha',
    });
    await expect(modal).toBeVisible();
    await expect(modal).toContainText(alpha.email);
    await expect(modal).toContainText(beta.email);
    await modal.locator('.monaco-button').filter({ hasText: /^Delete$/ }).click();
    await confirmRemovePromise;
    await expect(sidebar.locator('[data-account-id="acc-alpha"]')).toHaveCount(0);
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    // 3. Corrupt archive via real `antigravitySwitcher.importBackup` -> surfaces clean error with ZERO passphrase prompt & without losing Beta
    const corruptPath = path.join(wb.sandboxRoot, 'corrupt-backup.json');
    fs.writeFileSync(corruptPath, '{"magic":"invalid-archive"}', 'utf8');
    const badImportPromise = wb.executeCommand('antigravitySwitcher.importBackup');
    await submitSimpleFileDialog(corruptPath);
    await badImportPromise;
    await expect(sidebar.locator('[data-account-id="acc-beta"]')).toHaveCount(1);

    // 4. Wrong passphrase on encrypted `v3` backup -> surfaces clean error toast WITHOUT corrupting vault or losing Beta,
    //    then clicking the toast's real 'Try Again' CTA reopens 'Decrypt Account Backup' directly and restores Alpha cleanly!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    const wrongPassImportPromise = wb.executeCommand('antigravitySwitcher.importBackup');
    await submitSimpleFileDialog(exportedPath, false);
    await expect(quickTitle).toContainText('Decrypt Account Backup', { timeout: 10_000 });
    await quickInput.fill('Wrong-Passphrase-999!');
    await quickInput.press('Enter');
    await wrongPassImportPromise;

    const wrongPassToast = page
      .locator('.notification-list-item, .notifications-toasts .notification-toast')
      .filter({ hasText: 'Incorrect backup passphrase' })
      .first();
    if (!(await wrongPassToast.isVisible().catch(() => false))) {
      await wb.executeCommand('notifications.showList').catch(() => undefined);
    }
    await expect(wrongPassToast).toBeVisible({ timeout: 10_000 });
    await expect(sidebar.locator('[data-account-id]')).toHaveCount(1);
    await expect(sidebar.locator('[data-account-id="acc-beta"]')).toHaveCount(1);

    // 5. Closed-loop recovery: click 'Try Again' on the wrong-passphrase toast -> reopens 'Decrypt Account Backup' directly (no file picker!) -> restores Alpha
    const tryAgainBtn = wrongPassToast
      .locator('a.monaco-button, .monaco-button')
      .filter({ hasText: 'Try Again' })
      .first();
    await expect(tryAgainBtn).toBeVisible({ timeout: 5_000 });
    await tryAgainBtn.click();

    await expect(quickTitle).toContainText('Decrypt Account Backup', { timeout: 10_000 });
    await quickInput.fill(backupPass);
    await quickInput.press('Enter');
    await expect(sidebar.locator('[data-account-id]')).toHaveCount(2, { timeout: 15_000 });
    await expect(sidebar.locator('#app')).toContainText(alpha.email);

    // 6. Legacy `ag-account-switcher-archive-v2` archive imports seamlessly with ZERO passphrase prompt!
    const nowSec = Math.floor(Date.now() / 1000);
    const legacyV2Path = path.join(wb.sandboxRoot, 'legacy-v2-backup.json');
    fs.writeFileSync(
      legacyV2Path,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: nowSec,
        profiles: [
          {
            id: 'acc-gamma-legacy-v2',
            email: gamma.email,
            display_name: gamma.name,
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: 'ya29.legacy_v2_gamma_at',
                refresh_token: gamma.refreshToken,
                expires_in: 3600,
                expires_at: nowSec + 3600,
                token_type: 'Bearer',
              },
            },
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: nowSec - 600,
            last_used: nowSec - 60,
          },
        ],
      }),
      'utf8',
    );
    const legacyImportPromise = wb.executeCommand('antigravitySwitcher.importBackup');
    await submitSimpleFileDialog(legacyV2Path);
    await legacyImportPromise;
    await expect(sidebar.locator('[data-account-id]')).toHaveCount(3);
    await expect(sidebar.locator('#app')).toContainText(gamma.email);
  });

  e2e('syncs Footer Auto-refresh selector & non-preset settings (600s / 35%), rehydrates vscode.getState() across sidebar hide/re-open, and detects live external credential changes', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.86,
          gemini7d: 0.91,
        },
      ],
      alpha.email,
    );
    await wb.startFakeHub({ activeEmail: alpha.email });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 1. Change Footer `<select data-action="set-poll-interval">` to `2m` (120_000ms) -> updates VS Code setting!
    const pollSelect = sidebar.locator('select[data-action="set-poll-interval"]');
    await pollSelect.selectOption('120000');
    await expect
      .poll(async () => (await wb.companionRpc<{ value: number }>('getSetting', { key: 'pollIntervalSeconds' })).value)
      .toBe(120);

    // 2. Non-preset VS Code Settings (`pollIntervalSeconds = 600`, `quotaAlertThreshold = 35`, `diagnosticMode = true`)
    await wb.companionRpc('setSetting', { key: 'pollIntervalSeconds', value: 600 });
    await wb.companionRpc('setSetting', { key: 'quotaAlertThreshold', value: 35 });
    await wb.companionRpc('setSetting', { key: 'diagnosticMode', value: true });

    await expect(pollSelect).toHaveValue('600000');
    await expect(pollSelect.locator('option:checked')).toHaveText('10m');
    await expect(sidebar.locator('#asThresholdBtn')).toContainText('≤ 35%');

    // Open threshold dropdown on non-preset 35% and navigate via keyboard ArrowDown + Escape without throwing
    await sidebar.locator('#asThresholdBtn').click();
    await expect(sidebar.locator('#asThresholdMenu')).toBeVisible();
    await sidebar.locator('#asThresholdMenu .as-menu-opt').first().press('ArrowDown');
    await sidebar.locator('#asThresholdMenu .as-menu-opt').nth(1).press('Escape');
    await expect(sidebar.locator('#asThresholdMenu')).toBeHidden();
    await expect(sidebar.locator('#asThresholdBtn')).toHaveAttribute('aria-expanded', 'false');

    // 3. Switch to `Activity` tab (`30d` range), close Sidebar (`retainContextWhenHidden: false`), and re-open -> Frame-1 `vscode.getState()` rehydration!
    await sidebar.locator('#tab-btn-activity').click();
    await sidebar.locator('[data-action="set-activity-range"][data-range="30d"]').click();
    await expect(
      sidebar.locator('[data-action="set-activity-range"][data-range="30d"]'),
    ).toHaveAttribute('aria-pressed', 'true');

    await wb.executeCommand('workbench.action.closeSidebar');
    const reopenedSidebar = await wb.getSidebarFrame();
    await expect(reopenedSidebar.locator('#tab-btn-activity')).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(
      reopenedSidebar.locator('[data-action="set-activity-range"][data-range="30d"]'),
    ).toHaveAttribute('aria-pressed', 'true');

    // Return to Accounts tab and enable `autoCaptureOnStartup: true` + `liveExternalSync: true`
    await reopenedSidebar.locator('#tab-btn-accounts').click();
    await wb.companionRpc('setSetting', { key: 'autoCaptureOnStartup', value: true });
    await wb.companionRpc('setSetting', { key: 'liveExternalSync', value: true });

    // 4. Simulate an external `agy auth login` for Gamma (clearing prior keyring & unified fallback slots + writing `<sandbox>/home/.gemini/*`)
    //    WITHOUT calling `refreshAll` -> `ExternalSyncWatcher` detects the external login and auto-captures Gamma into the Sidebar across Win/Linux/macOS!
    fs.rmSync(path.join(wb.sandboxRoot, 'keyring'), { recursive: true, force: true });
    const geminiDir = path.join(wb.sandboxRoot, 'home', '.gemini');
    for (const staleRel of [
      'jetski-standalone-oauth-token-unified',
      'antigravity-unified-session',
      'jetski-standalone-oauth-token-unified-session',
      'oauth_creds.json',
      path.join('antigravity-cli', 'antigravity-oauth-token-unified'),
      path.join('antigravity-cli', 'antigravity-oauth-token-unified-session'),
      path.join('antigravity-cli', 'antigravity-oauth-token'),
      path.join('antigravity', 'antigravity-oauth-token-unified'),
      path.join('antigravity', 'antigravity-oauth-token-unified-session'),
      path.join('antigravity', 'antigravity-oauth-token'),
    ]) {
      fs.rmSync(path.join(geminiDir, staleRel), { force: true });
    }
    fs.writeFileSync(
      path.join(geminiDir, 'jetski-standalone-oauth-token'),
      JSON.stringify({
        token: {
          access_token: 'ya29.live_watcher_gamma',
          refresh_token: gamma.refreshToken,
          token_type: 'Bearer',
          expiry: new Date(Date.now() + 3600_000).toISOString(),
        },
        id_token_email: gamma.email,
      }),
      'utf8',
    );
    fs.writeFileSync(
      path.join(geminiDir, 'google_accounts.json'),
      JSON.stringify({ active: gamma.email, old: [alpha.email] }),
      'utf8',
    );
    wb.updateHubControl({ activeEmail: gamma.email });

    await expect(reopenedSidebar.locator('#app')).toContainText(gamma.email, { timeout: 25_000 });
  });

  e2e('controls 10th setting cliAutoEnableSharedServer via native Settings UI and provisions Host + WSL settings.json without clobbering user opt-outs or malformed JSON', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const hostSettingsPath = path.join(
      wb.sandboxRoot,
      'home',
      '.gemini',
      'antigravity-cli',
      'settings.json',
    );
    const wslSettingsPath = path.join(
      wb.sandboxRoot,
      'wsl-home',
      '.gemini',
      'antigravity-cli',
      'settings.json',
    );

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
        },
      ],
      alpha.email,
    );

    // 1. Open native VS Code Settings UI and uncheck `cliAutoEnableSharedServer`
    let verifiedOpenSettingsOnce = false;
    const openSharedServerCheckbox = async () => {
      if (!verifiedOpenSettingsOnce) {
        await wb.executeCommand('antigravitySwitcher.openSettings');
        await expect(page.locator('.settings-editor')).toBeVisible();
        verifiedOpenSettingsOnce = true;
      }
      await wb.executeCommand(
        'workbench.action.openSettings',
        'antigravitySwitcher.cliAutoEnableSharedServer',
      );
      const settingsEditor = page.locator('.settings-editor');
      await expect(settingsEditor).toBeVisible();
      const sharedServerRow = settingsEditor
        .locator('.setting-item-bool')
        .filter({ hasText: 'Cli Auto Enable Shared Server' })
        .first();
      await expect(sharedServerRow).toBeVisible();
      return sharedServerRow.locator('[role="checkbox"]').first();
    };
    const closeSettingsOverlay = async () => {
      await wb.executeCommand('workbench.action.closeActiveEditor').catch(() => undefined);
      if ((await page.locator('.monaco-modal-editor-block').count()) > 0) {
        await page.keyboard.press('Escape');
      }
      await expect(page.locator('.monaco-modal-editor-block')).toHaveCount(0);
    };

    const sharedServerCheckbox = await openSharedServerCheckbox();
    await expect(sharedServerCheckbox).toHaveAttribute('aria-checked', 'true');
    await sharedServerCheckbox.click();
    await expect(sharedServerCheckbox).toHaveAttribute('aria-checked', 'false');
    await expect
      .poll(() => wb.companionRpc<{ value: boolean }>('getSetting', { key: 'cliAutoEnableSharedServer' }))
      .toEqual({ value: false });
    await closeSettingsOverlay();

    // 2. Delete Host & WSL settings.json -> switch to Beta with `cliAutoEnableSharedServer: false`
    //    MUST pass `--no-cli-auto-shared-server` and create NEITHER Host nor WSL settings.json!
    fs.rmSync(hostSettingsPath, { force: true });
    fs.rmSync(wslSettingsPath, { force: true });
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    expect(fs.existsSync(hostSettingsPath)).toBe(false);
    expect(fs.existsSync(wslSettingsPath)).toBe(false);

    // 3. Re-check `Cli Auto Enable Shared Server` in native Settings UI -> triggers `ping --ensure-cli-shared-server`
    //    immediately provisioning Host `antigravity-cli/settings.json` with `"sharedServer": "auto-start"`!
    const sharedServerCheckboxAgain = await openSharedServerCheckbox();
    await expect(sharedServerCheckboxAgain).toHaveAttribute('aria-checked', 'false');
    await sharedServerCheckboxAgain.click();
    await expect(sharedServerCheckboxAgain).toHaveAttribute('aria-checked', 'true');
    await expect
      .poll(() => {
        if (!fs.existsSync(hostSettingsPath)) return null;
        try {
          return (JSON.parse(fs.readFileSync(hostSettingsPath, 'utf8')) as { sharedServer?: string })
            .sharedServer;
        } catch {
          return null;
        }
      })
      .toBe('auto-start');
    await closeSettingsOverlay();

    // 4. Switch to Alpha -> also provisions WSL `settings.json` when unset
    await sidebar
      .locator('.standby-card[data-account-id="acc-alpha"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);
    expect(fs.existsSync(wslSettingsPath)).toBe(true);
    expect(
      (JSON.parse(fs.readFileSync(wslSettingsPath, 'utf8')) as { sharedServer?: string })
        .sharedServer,
    ).toBe('auto-start');

    // 5. Explicit user choices (`"off"` on Host, `"attach"` on WSL) + sibling keys MUST NEVER be clobbered!
    fs.writeFileSync(
      hostSettingsPath,
      JSON.stringify({ sharedServer: 'off', colorScheme: 'dark' }),
      'utf8',
    );
    fs.writeFileSync(
      wslSettingsPath,
      JSON.stringify({ shared_server: 'attach', customFlag: true }),
      'utf8',
    );
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    expect(JSON.parse(fs.readFileSync(hostSettingsPath, 'utf8'))).toEqual({
      sharedServer: 'off',
      colorScheme: 'dark',
    });
    expect(JSON.parse(fs.readFileSync(wslSettingsPath, 'utf8'))).toEqual({
      shared_server: 'attach',
      customFlag: true,
    });

    // 6. Malformed JSON in Host settings.json MUST be preserved verbatim without breaking switch
    const corruptRaw = '{not-valid-json-do-not-clobber';
    fs.writeFileSync(hostSettingsPath, corruptRaw, 'utf8');
    await sidebar
      .locator('.standby-card[data-account-id="acc-alpha"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);
    expect(fs.readFileSync(hostSettingsPath, 'utf8')).toBe(corruptRaw);
  });
});
