import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

function buildAutoSwitchProfiles() {
  const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
  return [
    {
      id: 'acc-alpha',
      email: alpha.email,
      refreshToken: alpha.refreshToken,
      tier: alpha.tier,
      gemini5h: 0.92,
      gemini7d: 0.88,
      claude5h: 0.64,
      claude7d: 0.81,
    },
    {
      id: 'acc-beta',
      email: beta.email,
      refreshToken: beta.refreshToken,
      tier: beta.tier,
      gemini5h: 0.86,
      gemini7d: 0.91,
      claude5h: 0.89,
      claude7d: 0.85,
    },
    {
      id: 'acc-gamma',
      email: gamma.email,
      refreshToken: gamma.refreshToken,
      tier: gamma.tier,
      gemini5h: 0.44,
      gemini7d: 0.76,
      claude5h: 0.35,
      claude7d: 0.72,
    },
  ];
}

e2e.describe('03 — Auto-Switch Failover, Live Hub Override, Settings Parity, Cooldown & CLI Guard', () => {
  e2e('shows actionable low-quota toast when Auto-Switch is OFF and respects Mute until quota recovers', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.04 });

    // Live FakeAgyHub + CloudCode report 4% (<= 10% default E2E threshold)
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.04,
      claude5hFraction: 0.64,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Ensure notification toast or notification center displays the low-quota warning
    const toast = page
      .locator('.notification-list-item')
      .filter({ hasText: `Antigravity quota for ${alpha.email} is low` })
      .first();
    if (!(await toast.isVisible().catch(() => false))) {
      await wb.executeCommand('notifications.showList').catch(() => undefined);
    }

    await expect(toast).toBeVisible();
    await expect(toast).toContainText(`Switch to ${beta.email}`);

    // Click Mute -> active stays Alpha, and subsequent refreshes while low in the same 5h window do not re-prompt
    await toast.locator('a.monaco-button, .monaco-button').filter({ hasText: /^Mute$/ }).click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);

    await new Promise((r) => setTimeout(r, 1_650));
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity quota for ${alpha.email} is low` }),
    ).toHaveCount(0);

    // Once quota recovers above threshold (75%) and later drops again (3%), mute auto-clears!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.75 });
    wb.updateHubControl({ gemini5hFraction: 0.75 });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await new Promise((r) => setTimeout(r, 1_650));
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.03 });
    wb.updateHubControl({ gemini5hFraction: 0.03 });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity quota for ${alpha.email} is low` })
        .first(),
    ).toBeVisible();
  });

  e2e('switches immediately (0s lag) when enabling Auto-Switch and tuning threshold/pool in Sidebar Control Pod', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);

    // Gemini 5h is 12% (above default 10% threshold, below 15%), while Claude 5h is healthy at 85%.
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.12, claude5h: 0.85 });
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.12,
      claude5hFraction: 0.85,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // 1. Select Threshold `≤ 15%` via real Control Pod dropdown HTML click
    await sidebar.locator('#asThresholdBtn').click();
    await sidebar.locator('#asThresholdMenu [data-action="select-as-threshold"][data-value="15"]').click();
    await expect(sidebar.locator('#asThresholdBtn')).toContainText('≤ 15%');

    // 2. Select Monitored Pool `Gemini` via real Control Pod dropdown HTML click
    await sidebar.locator('#asPoolBtn').click();
    await sidebar.locator('#asPoolMenu [data-action="select-as-pool"][data-value="gemini"]').click();
    await expect(sidebar.locator('#asPoolBtn')).toContainText('Gemini');

    // 3. Toggle Auto-Switch ON -> triggers immediate failover to Beta (86%) without waiting 60s
    const toggle = sidebar.locator('[data-action="toggle-autoswitch"]');
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await toggle.click();

    await expect(toggle).toHaveAttribute('aria-checked', 'true');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    await wb.saveEvidenceScreenshot('03-autoswitch-control-pod-failover');
  });

  e2e('triggers immediate failover when enabling Auto-Switch via native VS Code Settings UI / Configuration', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.04 });
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.04,
      claude5hFraction: 0.64,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Open native VS Code Settings filtered to this extension (no custom Settings Webview!)
    await wb.executeCommand('antigravitySwitcher.openSettings');
    await expect(page.locator('.settings-editor')).toBeVisible();

    // Toggle the real checkbox for `Auto Switch Enabled` inside VS Code's native Settings Editor DOM
    const autoSwitchCheckbox = page
      .locator('.settings-editor .setting-item')
      .filter({ hasText: 'Auto Switch Enabled' })
      .locator('.monaco-custom-toggle, [role="checkbox"]')
      .first();
    await expect(autoSwitchCheckbox).toBeVisible();
    await autoSwitchCheckbox.click();

    // SwitcherController.handleConfigurationChange must evaluate immediately (0s lag) -> switches to Beta!
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
    await expect(sidebar.locator('[data-action="toggle-autoswitch"]')).toHaveAttribute(
      'aria-checked',
      'true',
    );
  });

  e2e('enforces cooldown anti-oscillation window before chaining a second failover to Account #3', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.03, claude5h: 0.03 });

    // Pin low quota across switches so Beta ALSO reports 3% right after Alpha -> Beta failover
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.03,
      claude5hFraction: 0.03,
      pinLowQuotaAfterReconnect: true,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Enable Auto-Switch -> immediately fails over Alpha (3%) -> Beta (86%)
    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    // Immediate refresh inside 1500ms sandbox cooldown MUST NOT oscillate to Gamma yet
    wb.mockGoogle.updateQuotaByEmail(beta.email, { gemini5h: 0.03, claude5h: 0.03 });
    wb.updateHubControl({ activeEmail: beta.email, gemini5hFraction: 0.03 });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    // Once cooldown expires (>1500ms), next refresh cleanly chains Beta (3%) -> Gamma (44%)!
    await new Promise((r) => setTimeout(r, 1_650));
    wb.updateHubControl({ pinLowQuotaAfterReconnect: false, gemini5hFraction: 0.03 });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(gamma.email);
  });

  e2e('fails closed without error modal spam when standalone agy CLI is running, then resumes once CLI exits', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);
    wb.writeRuntimeState({
      ide_running: true,
      classic_running: false,
      agy_cli_active: true,
    });

    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.02 });
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.02,
      claude5hFraction: 0.5,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Turn Auto-Switch ON while standalone `agy` CLI is active -> fail-closed (remains on Alpha)
    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await new Promise((r) => setTimeout(r, 400));
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // Standalone CLI exits + cooldown passes -> next refresh automatically switches to Beta!
    wb.writeRuntimeState({
      ide_running: true,
      classic_running: false,
      agy_cli_active: false,
    });
    await new Promise((r) => setTimeout(r, 1_650));
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
  });

  e2e('fails closed on WSL active agy CLI & Unverifiable WSL probe, unlocks when syncWsl is disabled, and rotates on Claude-only low pool', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);

    // Gemini 5h is healthy (92%), ONLY Claude 5h drops to 3%
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.92, claude5h: 0.03 });
    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.92,
      claude5hFraction: 0.03,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Select Claude pool in Control Pod
    await sidebar.locator('#asPoolBtn').click();
    await sidebar.locator('#asPoolMenu [data-action="select-as-pool"][data-value="claude"]').click();

    // 1. WSL active standalone `agy` CLI blocks Auto-Switch fail-closed
    wb.writeRuntimeState({
      ide_running: true,
      classic_running: false,
      agy_cli_active: false,
      wsl_active_distro: 'Ubuntu-24.04',
    });
    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await new Promise((r) => setTimeout(r, 400));
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // 2. Unverifiable WSL `/proc` probe ALSO fails closed (`SWT-004`)
    await new Promise((r) => setTimeout(r, 1_650));
    wb.writeRuntimeState({
      ide_running: true,
      classic_running: false,
      agy_cli_active: false,
      wsl_unverifiable_reason: 'Simulated wsl.exe /proc timeout',
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // 3. Disabling `syncWsl` skips WSL probe -> next refresh after cooldown fails over Alpha (Claude 3%) -> Beta (Claude 89%)!
    await wb.companionRpc('setSetting', { key: 'syncWsl', value: false });
    await new Promise((r) => setTimeout(r, 1_650));
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);
  });

  e2e('updates live VS Code Status Bar text and error state across statusBarPool modes ("claude", "both", "auto" Claude 0%, "iconOnly")', async ({
    wb,
    page,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(buildAutoSwitchProfiles(), alpha.email);

    // 1. Default statusBarPool="auto" (healthy Gemini 92% / Claude 64%)
    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: 92% · 7d: 88%' }).first(),
    ).toBeVisible();

    // 2. statusBarPool="claude" -> renders Claude 5h/7d
    await wb.companionRpc('setSetting', { key: 'statusBarPool', value: 'claude' });
    await expect(
      page.locator('.statusbar-item').filter({ hasText: 'C 5h: 64% · 7d: 81%' }).first(),
    ).toBeVisible();

    // 3. statusBarPool="both" -> renders compact G/C 5h summary
    await wb.companionRpc('setSetting', { key: 'statusBarPool', value: 'both' });
    await expect(
      page.locator('.statusbar-item').filter({ hasText: 'G 92% · C 64%' }).first(),
    ).toBeVisible();

    // 4. Claude drops to 0% while Gemini stays 92% under statusBarPool="auto" + autoSwitchPool="any"
    //    -> surfaces C 5h: 0% · 7d: 81% with VS Code errorBackground (.error-kind)
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.92, claude5h: 0 });
    await wb.companionRpc('setSetting', { key: 'statusBarPool', value: 'auto' });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    const claudeZeroBar = page
      .locator('.statusbar-item')
      .filter({ hasText: 'C 5h: 0% · 7d: 81%' })
      .first();
    await expect(claudeZeroBar).toBeVisible();
    await expect(claudeZeroBar).toHaveClass(/error-kind/);

    // 5. statusBarPool="iconOnly" removes numeric metrics while preserving errorBackground
    await wb.companionRpc('setSetting', { key: 'statusBarPool', value: 'iconOnly' });
    await expect(
      page.locator('.statusbar-item').filter({ hasText: 'C 5h: 0%' }),
    ).toHaveCount(0);
    await expect(
      page.locator('.statusbar-item.error-kind').filter({ has: page.locator('.codicon-ag-switcher-logo') }).first(),
    ).toBeVisible();
  });
});
