import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect, type PortableProfileSeed } from '../fixtures/vscode-harness';

e2e.describe('01 — Onboarding, HKDF Vault, Dirty Stress Layout & Tombstone Hygiene', () => {
  e2e('renders empty-state welcome card (without Control Pod), wires Import Backup…, and shows Sign In in Status Bar', async ({
    wb,
    page,
    sidebar,
  }) => {
    await expect(sidebar.locator('.empty-state h2.em-title')).toHaveText('No Accounts Configured');
    await expect(sidebar.locator('section.control-pod')).toHaveCount(0);
    await expect(sidebar.locator('.empty-state button.btn-primary[data-action="add-account"]')).toBeVisible();
    await expect(sidebar.locator('.empty-state button.btn-quiet[data-action="capture-current"]')).toBeVisible();
    await expect(sidebar.locator('.empty-state [data-action="add-account-by-token"]')).toBeVisible();
    await expect(sidebar.locator('.empty-state [data-action="import-backup"]')).toBeVisible();

    const statusBarItem = page.locator('.statusbar-item').filter({ hasText: 'Sign In' }).first();
    await expect(statusBarItem).toBeVisible();

    const hasHorizontalOverflow = await sidebar.evaluate(() => {
      const root = document.getElementById('app');
      return (
        document.documentElement.scrollWidth > document.documentElement.clientWidth + 1 ||
        Boolean(root && root.scrollWidth > root.clientWidth + 1)
      );
    });
    expect(hasHorizontalOverflow).toBe(false);
    await wb.saveEvidenceScreenshot('01-empty-welcome-state');

    // Verify Empty-State `Import Backup…` button wires end-to-end (`webview -> SidebarProvider -> antigravitySwitcher.importBackup`)
    const alpha = DEFAULT_MOCK_ACCOUNTS[0];
    const seedBackupPath = path.join(wb.sandboxRoot, 'empty-state-restore.json');
    fs.writeFileSync(
      seedBackupPath,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: Math.floor(Date.now() / 1000),
        profiles: [
          {
            id: 'acc-empty-import-01',
            email: alpha.email,
            display_name: alpha.name,
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: 'ya29.empty_state_import_seed',
                refresh_token: alpha.refreshToken,
                expires_in: 3600,
                expires_at: Math.floor(Date.now() / 1000) + 3600,
                token_type: 'Bearer',
              },
            },
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: Math.floor(Date.now() / 1000),
            last_used: Math.floor(Date.now() / 1000),
          },
        ],
      }),
      'utf8',
    );

    await sidebar.locator('.empty-state [data-action="import-backup"]').click();
    const widget = page.locator('.quick-input-widget');
    const dialogInput = widget.locator('input.input');
    await expect(dialogInput).toBeVisible({ timeout: 10_000 });
    await expect
      .poll(async () => (await dialogInput.inputValue()).trim().length, { timeout: 5_000 })
      .toBeGreaterThan(0);
    await dialogInput.fill(seedBackupPath);
    await expect(dialogInput).toHaveValue(seedBackupPath);
    const okBtn = widget
      .locator('.quick-input-action .monaco-button')
      .filter({ hasText: /^OK$/ })
      .first();
    if (await okBtn.isVisible().catch(() => false)) {
      await okBtn.click();
    } else {
      await dialogInput.press('Enter');
    }
    const closedFirstTry = await widget
      .waitFor({ state: 'hidden', timeout: 2_500 })
      .then(() => true)
      .catch(() => false);
    if (!closedFirstTry && (await dialogInput.isVisible().catch(() => false))) {
      await dialogInput.fill(seedBackupPath);
      await dialogInput.press('Enter');
    }
    await expect(widget).toBeHidden({ timeout: 8_000 });

    // Importing 1 account transitions cleanly out of Empty State -> reveals Control Pod (`data-single-account="true"`) + account card
    await expect(sidebar.locator('.empty-state')).toHaveCount(0);
    await expect(sidebar.locator('section.control-pod')).toHaveAttribute('data-single-account', 'true');
    await expect(sidebar.locator('[data-account-id="acc-empty-import-01"]')).toBeVisible();

    // Smoke-check native VS Code Walkthrough renders cleanly without error
    await wb.executeCommand(
      'workbench.action.openWalkthrough',
      'pnam1609.ag-account-switcher#agSwitcher.welcome',
      false,
    );
    const walkthroughView = page.locator('.gettingStartedContainer');
    await expect(walkthroughView).toBeVisible({ timeout: 10_000 });
    await expect(walkthroughView).toContainText('Get Started with AG Account Switcher');
    await expect(walkthroughView).toContainText('Connect Your Accounts');
    await expect(walkthroughView).toContainText('Enable Proactive Auto-Switch');
    await expect(walkthroughView).toContainText('Zero-Interrupt IDE, Desktop & agy CLI Resume');
    await wb.executeCommand('workbench.action.closeActiveEditor');
  });

  e2e('adds account via real VS Code QuickInput, rejecting ya29 access_token and hydrating Hero + Status Bar', async ({
    wb,
    page,
    sidebar,
  }) => {
    await sidebar.locator('[data-action="add-account-by-token"]').click();

    const input = page.locator('.quick-input-widget input.input');
    await expect(input).toBeVisible();

    // 1. Hostile / invalid short-lived access_token -> rejected live by QuickInput validateInput
    await input.fill('ya29.a0ShortLivedAccessTokenShouldBeRejectedInQuickInput');
    await expect(page.locator('.quick-input-message')).toContainText(
      'Short-lived access_token (ya29...) is not supported',
    );
    await input.press('Enter');
    await expect(input).toBeVisible();

    // 2. Valid refresh_token -> piped over stdin to ag-switcher-core -> exchanged against loopback MockGoogleCloudServer
    const alpha = DEFAULT_MOCK_ACCOUNTS[0];
    await input.fill(alpha.refreshToken);
    await input.press('Enter');

    const hero = sidebar.locator('.hero-card');
    await expect(hero).toBeVisible();
    await expect(hero.locator('.hero-email')).toHaveText(alpha.email);
    await expect(hero.locator('.tier-pill')).toHaveText('Ultra');
    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
    await expect(hero.locator('.pool-gemini .meter-pct').nth(1)).toHaveText('88%');

    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: 92% · 7d: 88%' }).first(),
    ).toBeVisible();

    // Zero-secret leakage invariant in rendered DOM
    const htmlSnapshot = await sidebar.locator('#app').innerHTML();
    expect(htmlSnapshot).not.toContain(alpha.refreshToken);
    expect(htmlSnapshot).not.toContain('ya29.');

    await wb.saveEvidenceScreenshot('01-hero-card-hydrated');
  });

  e2e('captures external local session from sandboxed ~/.gemini without overwriting existing vault accounts', async ({
    wb,
    sidebar,
  }) => {
    const alpha = DEFAULT_MOCK_ACCOUNTS[0];
    const gamma = DEFAULT_MOCK_ACCOUNTS[2];

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
      ],
      alpha.email,
    );
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // Simulate an external CLI/Desktop login writing gamma's standard token into <sandbox>/home/.gemini/
    const geminiDir = path.join(wb.sandboxRoot, 'home', '.gemini');
    fs.mkdirSync(geminiDir, { recursive: true });
    fs.writeFileSync(
      path.join(geminiDir, 'jetski-standalone-oauth-token'),
      JSON.stringify({
        token: {
          access_token: 'ya29.external_gamma_seed',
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

    await wb.executeCommand('antigravitySwitcher.captureCurrent');

    // Both accounts must now exist in the vault & Sidebar (zero destructive overwrite)
    await expect(sidebar.locator('[data-account-id]')).toHaveCount(2);
    await expect(sidebar.locator('#app')).toContainText(alpha.email);
    await expect(sidebar.locator('#app')).toContainText(gamma.email);
  });

  e2e('renders 32 dirty stress accounts (150-char email + CJK/RTL + 30 standby rows) with zero horizontal overflow', async ({
    wb,
    sidebar,
  }) => {
    const longLocal = 'enterprise.platform.engineering.team.' + 'x'.repeat(92);
    const longEmail = `${longLocal}@corp-subdomain.example.org`; // 155 chars
    expect(longEmail.length).toBeGreaterThanOrEqual(150);

    const profiles: PortableProfileSeed[] = [
      {
        id: 'stress-active-00',
        email: longEmail,
        displayName: 'Nguyễn Văn Nam · العربية · 日本語 🚀',
        refreshToken: '1//0gStressActiveRefreshToken000000000000',
        tier: 'Google AI Ultra',
        gemini5h: 0.77,
        gemini7d: 0.83,
        claude5h: 0.51,
        claude7d: 0.69,
      },
    ];

    for (let i = 1; i <= 31; i++) {
      const pad = String(i).padStart(2, '0');
      profiles.push({
        id: `stress-standby-${pad}`,
        email: `duplicate.pool.worker.${pad}@loadtest-cluster.example.com`,
        displayName: `Worker Node #${pad} — 東京`,
        refreshToken: `1//0gStressStandbyRefreshToken_${pad}_${'9'.repeat(24)}`,
        tier: i % 3 === 0 ? 'Free' : 'Google AI Pro',
        gemini5h: Math.max(0.05, ((i * 7) % 95) / 100),
        gemini7d: 0.8,
        claude5h: 0.62,
        claude7d: 0.74,
      });
    }

    await wb.seedAccounts(profiles, longEmail);

    await expect(sidebar.locator('.hero-card')).toBeVisible();
    await expect(sidebar.locator('.standby-section .section-title')).toHaveText('STANDBY · 31');
    await expect(sidebar.locator('.standby-card')).toHaveCount(31);

    // Expand & collapse first Standby card's Claude quota fold via real HTML click
    const firstToggle = sidebar.locator('.standby-card [data-action="toggle-standby-expand"]').first();
    await expect(firstToggle).toHaveAttribute('aria-expanded', 'false');
    await firstToggle.click();
    await expect(sidebar.locator('.standby-card').first()).toHaveClass(/is-expanded/);
    await expect(sidebar.locator('.standby-card').first().locator('.pool-claude')).toBeVisible();

    const layoutAudit = await sidebar.evaluate(() => {
      const app = document.getElementById('app')!;
      const tabs = document.querySelector<HTMLElement>('.seg-tabs')!;
      const cards = Array.from(document.querySelectorAll<HTMLElement>('[data-account-id]'));
      const ids = cards.map((c) => c.dataset.accountId);
      const uniqueIds = new Set(ids);
      return {
        docOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        appOverflow: app.scrollWidth - app.clientWidth,
        tabOverflow: tabs.scrollWidth - tabs.clientWidth,
        totalCards: cards.length,
        uniqueCount: uniqueIds.size,
      };
    });

    expect(layoutAudit.docOverflow).toBeLessThanOrEqual(1);
    expect(layoutAudit.appOverflow).toBeLessThanOrEqual(1);
    expect(layoutAudit.tabOverflow).toBeLessThanOrEqual(1);
    expect(layoutAudit.totalCards).toBe(32);
    expect(layoutAudit.uniqueCount).toBe(32);
  });

  e2e('copies refresh token to sandboxed clipboard and removes account via HTML modal with tombstone protection', async ({
    wb,
    page,
    sidebar,
  }) => {
    const alpha = DEFAULT_MOCK_ACCOUNTS[0];
    const beta = DEFAULT_MOCK_ACCOUNTS[1];

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: beta.gemini5h,
          gemini7d: beta.gemini7d,
        },
      ],
      alpha.email,
    );

    // 1. Open [⋯] menu on Hero Card -> click Copy Refresh Token -> writes Alpha's refresh token strictly to <sandbox>/clipboard.txt
    await sidebar.locator('.hero-card [data-action="toggle-card-menu"]').click();
    await sidebar.locator('.hero-card [data-action="copy-account-token"]').click();
    await expect
      .poll(() => wb.readSandboxClipboard(), { timeout: 8_000 })
      .toBe(alpha.refreshToken);

    // 2. Export Argon2id + AES-256-GCM encrypted portable backup via real VS Code command (`files.simpleDialog.enable` + password InputBoxes)
    const backupPath = path.join(wb.sandboxRoot, 'portable-backup.json');
    const backupPass = 'E2E-Vault-Backup-Pass!2027';
    const exportPromise = wb.executeCommand('antigravitySwitcher.exportBackup');
    const dialogInput = page.locator('.quick-input-widget input.input');
    const dialogTitle = page.locator('.quick-input-title');
    await expect(dialogInput).toBeVisible();
    await dialogInput.fill(backupPath);
    await dialogInput.press('Enter');

    await expect(dialogTitle).toContainText('Encrypt Account Backup');
    await dialogInput.fill(backupPass);
    await dialogInput.press('Enter');

    await expect(dialogTitle).toContainText('Confirm Backup Passphrase');
    await dialogInput.fill(backupPass);
    await dialogInput.press('Enter');
    await exportPromise;

    expect(fs.existsSync(backupPath)).toBe(true);
    const exportedRaw = fs.readFileSync(backupPath, 'utf8');
    expect(exportedRaw).toContain('ag-account-switcher-archive-v3-encrypted');
    expect(exportedRaw).toContain('agsv3p:');
    expect(exportedRaw).not.toContain(alpha.refreshToken);
    expect(exportedRaw).not.toContain(beta.refreshToken);
    expect(exportedRaw).not.toContain('1//');
    expect(exportedRaw).not.toContain('ya29.');

    // 3. Open Standby [⋯] menu -> click Delete Account -> confirm modal 'Delete'
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="toggle-card-menu"]')
      .click();
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="remove-account"]')
      .click();

    const dialog = page.locator('.monaco-dialog-box');
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText(beta.email);
    await dialog.locator('.monaco-button').filter({ hasText: /^Delete$/ }).click();

    await expect(sidebar.locator('.standby-card')).toHaveCount(0);
    await expect(sidebar.locator('#app')).not.toContainText(beta.email);

    // Verify anti-resurrection tombstone digest was recorded in <sandbox>/vault/index.json
    const vaultIndex = JSON.parse(
      fs.readFileSync(path.join(wb.sandboxRoot, 'vault', 'index.json'), 'utf8'),
    ) as { tombstone_digests?: string[] };
    expect((vaultIndex.tombstone_digests || []).length).toBeGreaterThan(0);

    // Explicit encrypted backup import via real VS Code command prompts passphrase, clears tombstone, and restores Beta cleanly
    const importPromise = wb.executeCommand('antigravitySwitcher.importBackup');
    await expect(dialogInput).toBeVisible();
    await dialogInput.fill(backupPath);
    await dialogInput.press('Enter');

    await expect(dialogTitle).toContainText('Decrypt Account Backup');
    await dialogInput.fill(backupPass);
    await dialogInput.press('Enter');
    await importPromise;
    await expect(sidebar.locator('.standby-card')).toHaveCount(1);
    await expect(sidebar.locator('.standby-card .acct-email')).toHaveText(beta.email);
  });
});
