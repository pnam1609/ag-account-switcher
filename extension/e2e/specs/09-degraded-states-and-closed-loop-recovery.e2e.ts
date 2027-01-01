import * as fs from 'node:fs';
import * as path from 'node:path';
import type { Page } from '@playwright/test';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect, type WorkbenchTestController } from '../fixtures/vscode-harness';

interface RedactedListAccount {
  id: string;
  email: string;
  banned: boolean;
  validation_blocked: boolean;
  validation_url?: string;
  appeal_url?: string;
  quota?: {
    is_forbidden: boolean;
    subscription_tier?: string | null;
  };
}

async function clickNotificationButton(
  wb: WorkbenchTestController,
  page: Page,
  toastText: string,
  buttonText: string,
): Promise<void> {
  // Move pointer away from bottom-right Status Bar items so the Status Bar Hover SVG overlay
  // never intercepts clicks on notification toast buttons in the bottom-right corner.
  await page.mouse.move(10, 10);
  await page
    .locator('.monaco-hover')
    .first()
    .waitFor({ state: 'hidden', timeout: 3_000 })
    .catch(() => undefined);

  const btn = page
    .locator('.notification-list-item')
    .filter({ hasText: toastText })
    .locator('a.monaco-button, .monaco-button')
    .filter({ hasText: buttonText })
    .first();
  if (!(await btn.isVisible().catch(() => false))) {
    await wb.executeCommand('notifications.showList').catch(() => undefined);
  }
  await expect(btn).toBeVisible({ timeout: 10_000 });
  await btn.click();
}

e2e.describe('09 — Degraded Account States (S3..S8), 5-Surface Parity & Closed-Loop Recovery', () => {
  e2e('S6 (403 VALIDATION_REQUIRED): 5-surface parity (wide + 240px + Hover SVG + QuickPick click), Copy/Refresh toast CTAs, zero secret/URL leakage & clean recovery', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const alphaValidationUrl =
      'https://accounts.google.com/v3/signin/continue?plt=PLT_E2E_ALPHA_SECRET_999&continue=https://developers.google.com/gemini-code-assist/auth/auth_success_gemini&sarp=1';
    const betaValidationUrl =
      'https://accounts.google.com/v3/signin/continue?plt=PLT_E2E_BETA_SECRET_888&continue=https://developers.google.com/gemini-code-assist/auth/auth_success_gemini&sarp=1';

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

    // 1. Trigger authentic Google RPC ErrorInfo + Help `VALIDATION_REQUIRED` on BOTH Active (Hero) & Standby
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: alphaValidationUrl,
      validationLearnMoreUrl: 'https://support.google.com/accounts?p=al_alert',
      validationHelpLinks: [
        { description: 'Verify your account', url: alphaValidationUrl },
        { description: 'Learn more', url: 'https://support.google.com/accounts?p=al_alert' },
      ],
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: true,
      validationUrl: betaValidationUrl,
      validationHelpLinks: [{ description: 'Verify your account', url: betaValidationUrl }],
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 2. Wide Sidebar parity (Hero + Standby): `.err-full` visible, `.err-short` hidden, accurate button metadata
    const hero = sidebar.locator('.hero-card');
    const standby = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await expect(hero).toHaveClass(/is-blocked/);
    await expect(hero.locator('.active-dot')).toHaveClass(/is-error/);
    await expect(hero.locator('.err-full')).toBeVisible();
    await expect(hero.locator('.err-full')).toHaveText('Validation required · Verify Google account');
    await expect(hero.locator('.err-short')).toBeHidden();
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Verify');
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveAttribute(
      'aria-label',
      `Verify ${alpha.email}`,
    );
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveAttribute(
      'title',
      `Verify ${alpha.email} with Google`,
    );

    await expect(standby.locator('.err-full')).toBeVisible();
    await expect(standby.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );
    await expect(standby.locator('.err-short')).toBeHidden();
    await expect(standby.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    // 3. Narrow 240px Sidebar parity: `.err-short` visible, `.err-full` hidden, 0 horizontal overflow, buttons inside cards
    const narrowWidth = await wb.setSidebarWidth(240);
    expect(narrowWidth).toBeLessThanOrEqual(260);
    await expect(hero.locator('.err-short')).toBeVisible();
    await expect(hero.locator('.err-short')).toHaveText('Validation required');
    await expect(hero.locator('.err-full')).toBeHidden();
    await expect(standby.locator('.err-short')).toBeVisible();
    await expect(standby.locator('.err-short')).toHaveText('Validation required');
    await expect(standby.locator('.err-full')).toBeHidden();
    const narrowLayout = await sidebar.evaluate(() => {
      const h = document.querySelector('.hero-card');
      const hBtn = h?.querySelector('[data-action="reauth-account"]');
      const s = document.querySelector('.standby-card[data-account-id="acc-beta"]');
      const sBtn = s?.querySelector('[data-action="reauth-account"]');
      return {
        overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
        heroBtnInside:
          Boolean(h && hBtn) &&
          hBtn!.getBoundingClientRect().right <= h!.getBoundingClientRect().right + 1,
        standbyBtnInside:
          Boolean(s && sBtn) &&
          sBtn!.getBoundingClientRect().right <= s!.getBoundingClientRect().right + 1,
      };
    });
    expect(narrowLayout.overflow).toBe(false);
    expect(narrowLayout.heroBtnInside).toBe(true);
    expect(narrowLayout.standbyBtnInside).toBe(true);
    await wb.setSidebarWidth(320);

    // 4. Status Bar + Hover SVG Tooltip parity
    const statusBar = page.locator('.statusbar-item').filter({ hasText: 'Verify' }).first();
    await expect(statusBar).toBeVisible();
    const hoverSvg = await wb.readStatusBarHoverSvg(statusBar);
    expect(hoverSvg.svg).toContain('Validation Required · Verify Google account');
    expect(hoverSvg.svg).toContain(alpha.email);
    expect(hoverSvg.svg).toContain('Ultra');

    // 5. QuickPick Entry-Point Parity + Click-and-Outcome (clicking Standby `beta` row opens betaValidationUrl!)
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    wb.clearSandboxClipboard();
    wb.clearSandboxOutputLog();

    await statusBar.click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const alphaQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: alpha.email })
      .first();
    const betaQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: beta.email })
      .first();
    await expect(alphaQpRow).toContainText('Validation Required');
    await expect(alphaQpRow).toContainText('Google requires verification · Select to verify in browser');
    await expect(betaQpRow).toContainText('Validation Required');
    await betaQpRow.click();

    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([betaValidationUrl]);

    // 6. Toast CTA 1 (`Copy Verification URL`) writes exact Google URL to sandbox clipboard
    await clickNotificationButton(
      wb,
      page,
      `Google requires account verification for ${beta.email}`,
      'Copy Verification URL',
    );
    await expect.poll(() => wb.readSandboxClipboard(), { timeout: 8_000 }).toBe(betaValidationUrl);

    // 7. Zero-Leakage Check: raw `?plt=...` challenge query must NEVER appear in Webview DOM, vscode.getState(), or OutputChannel
    const webviewSnapshot = await sidebar.evaluate(() => ({
      html: document.getElementById('app')?.innerHTML || '',
    }));
    expect(webviewSnapshot.html).not.toContain('PLT_E2E_ALPHA_SECRET_999');
    expect(webviewSnapshot.html).not.toContain('PLT_E2E_BETA_SECRET_888');
    expect(webviewSnapshot.html).not.toContain('accounts.google.com/v3/signin');

    const outputLog = wb.readSandboxOutputLog();
    expect(outputLog).toContain('[Verify] Opening Google verification page (accounts.google.com)');
    expect(outputLog).not.toContain('PLT_E2E_BETA_SECRET_888');

    // 8. Hero [Verify] -> Toast CTA 2 (`Refresh Status`) heals ONLY Alpha and wipes `validation_url` in Vault/CLI
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([alphaValidationUrl]);

    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: false,
      validationUrl: undefined,
      validationHelpLinks: undefined,
    });
    wb.mockGoogle.clearRequestLog();
    await clickNotificationButton(
      wb,
      page,
      `Google requires account verification for ${alpha.email}`,
      'Refresh Status',
    );

    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
    await expect(hero).not.toHaveClass(/is-blocked/);
    await expect(hero.locator('.active-dot')).not.toHaveClass(/is-error/);
    const healthyStatusBar = page
      .locator('.statusbar-item')
      .filter({ hasText: '5h: 92% · 7d: 88%' })
      .first();
    await expect(healthyStatusBar).toBeVisible();

    // Targeted refresh only hit Alpha on CloudCode summary endpoint
    const summaryEmails = wb.mockGoogle
      .getRequestLog()
      .filter((r) => r.pathname === '/v1internal:retrieveUserQuotaSummary')
      .map((r) => r.email);
    expect(summaryEmails).toEqual([alpha.email]);

    // Hover SVG restores healthy Gemini/Claude bars
    const healedSvg = await wb.readStatusBarHoverSvg(healthyStatusBar);
    expect(healedSvg.svg).not.toContain('Validation Required');
    expect(healedSvg.svg).toContain('92%');

    // Vault JSON and CLI DTO cleared `validation_blocked` & `validation_url`
    const listedAfterAlpha = wb.invokeCoreCliJson<{ accounts: RedactedListAccount[] }>(['list']);
    const alphaDto = listedAfterAlpha.accounts.find((a) => a.id === 'acc-alpha');
    expect(alphaDto?.validation_blocked).toBe(false);
    expect(alphaDto?.validation_url).toBeUndefined();
    const alphaDisk = JSON.parse(
      fs.readFileSync(path.join(wb.sandboxRoot, 'vault', 'accounts', 'acc-alpha.json'), 'utf8'),
    ) as { validation_blocked: boolean; validation_url?: string };
    expect(alphaDisk.validation_blocked).toBe(false);
    expect(alphaDisk.validation_url).toBeUndefined();

    // 9. Already-unlocked Standby [Verify] click: heals cleanly with 0 browser opens + "Account verified" toast
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: false,
      validationUrl: undefined,
      validationHelpLinks: undefined,
    });
    wb.clearOpenedUrls();
    await standby.locator('[data-action="reauth-account"]').click();

    await expect(standby).not.toHaveClass(/is-blocked/);
    await expect(standby.locator('.pool-gemini .meter-pct').first()).toHaveText('86%');
    expect(wb.readOpenedUrls()).toEqual([]);
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Account verified: ${beta.email} is now active.` })
        .first(),
    ).toBeVisible({ timeout: 8_000 });
    await wb.saveEvidenceScreenshot('09-validation-required-closed-loop-recovered');
  });

  e2e('S6 edge cases: fresh quota=null account via addAccountByToken, google.rpc.Help fallback over spoofed metadata URL, and no-URL warning toast -> Re-authenticate (OAuth) recovery', async ({
    wb,
    page,
    sidebar,
  }) => {
    const freshToken = '1//0gE2EFreshVerifyAccountToken777777777777777';
    const freshEmail = 'fresh.verify@gmail.com';
    const safeHelpUrl =
      'https://accounts.google.com/v3/signin/continue?plt=SAFE_HELP_LINK_777&continue=https://developers.google.com/gemini-code-assist/auth/auth_success_gemini';

    wb.mockGoogle.registerAccount({
      refreshToken: freshToken,
      email: freshEmail,
      name: 'Fresh Verify User',
      tier: 'Free',
      projectId: 'aicode-consumers',
      gemini5h: 0.9,
      gemini7d: 0.95,
      claude5h: 0.85,
      claude7d: 0.9,
      validationBlocked: true,
      // Spoofed phishing lookalike in metadata MUST be rejected in favor of authentic google.rpc.Help link!
      validationUrl: 'https://accounts.google.com.evil.example/steal',
      validationHelpLinks: [
        { description: 'Learn more', url: 'https://support.google.com/accounts?p=al_alert' },
        { description: 'Verify your account', url: safeHelpUrl },
      ],
    });

    // 1. Add fresh account (`quota: null` initially) via real QuickInput `addAccountByToken`
    void wb.executeCommand('antigravitySwitcher.addAccountByToken');
    const input = page.locator('.quick-input-widget input.input');
    await expect(input).toBeVisible();
    await input.fill(freshToken);
    await input.press('Enter');

    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.hero-email')).toHaveText(freshEmail);
    await expect(hero.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );
    await expect(hero).not.toContainText('Waiting for quota data…');

    const listed = wb.invokeCoreCliJson<{ accounts: RedactedListAccount[] }>(['list']);
    const freshDto = listed.accounts.find((a) => a.email === freshEmail);
    expect(freshDto?.validation_blocked).toBe(true);
    expect(freshDto?.quota?.is_forbidden).toBe(true);
    expect(freshDto?.validation_url).toBe(safeHelpUrl);

    // 2. Clicking [Verify] opens the safe google.rpc.Help URL (NEVER the spoofed evil.example URL)
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([safeHelpUrl]);

    // 3. No-URL / hostile-only branch: omit Help links & return unsafe loopback/null URL -> opens NOTHING, shows warning toast
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(freshEmail, {
      validationUrl: null,
      validationHelpLinks: [],
    });
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();

    await wb.executeCommand('notifications.showList').catch(() => undefined);
    const noLinkToast = page
      .locator('.notification-list-item')
      .filter({ hasText: 'did not provide a direct verification link' })
      .first();
    await expect(noLinkToast).toBeVisible({ timeout: 10_000 });
    expect(wb.readOpenedUrls()).toEqual([]);

    // 4. Click `Re-authenticate (OAuth)` CTA on the warning toast -> complete loopback PKCE -> recovers cleanly!
    wb.mockGoogle.updateQuotaByEmail(freshEmail, {
      validationBlocked: false,
      validationUrl: undefined,
    });
    wb.mockGoogle.setNextOAuthLoginAccount(freshToken);
    await clickNotificationButton(
      wb,
      page,
      'did not provide a direct verification link',
      'Re-authenticate (OAuth)',
    );

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const authUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(authUrl);

    await expect(hero).not.toHaveClass(/is-blocked/);
    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('90%');
  });

  e2e('S7 (403 TOS_VIOLATION w/ & w/o appeal_url + Generic 403 Hero): [Appeal] vs [Check], tier preservation on loadCodeAssist 403, Hover SVG, QuickPick, & Auto-Switch failover', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
    const deltaToken = '1//0gE2EDeltaHealthyReserveAccount444444444444';
    const deltaEmail = 'delta.healthy@corp.example';
    const appealUrl = 'https://support.google.com/accounts/contact/disabled2?acct=alpha';

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.95,
          gemini7d: 0.9,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.91,
          gemini7d: 0.9,
        },
        {
          id: 'acc-gamma',
          email: gamma.email,
          refreshToken: gamma.refreshToken,
          tier: gamma.tier,
          gemini5h: 0.78,
          gemini7d: 0.82,
        },
        {
          id: 'acc-delta',
          email: deltaEmail,
          refreshToken: deltaToken,
          tier: 'Google AI Pro',
          gemini5h: 0.81,
          gemini7d: 0.88,
        },
      ],
      alpha.email,
    );

    // Alpha: TOS_VIOLATION with appeal_url via google.rpc.Help + loadCodeAssist 403 (tier MUST stay Ultra!)
    // Beta:  TOS_VIOLATION WITHOUT appeal_url (null -> [Check] CTA!)
    // Gamma: Generic 403 SUBSCRIPTION_REQUIRED
    // Delta: Healthy standby reserve
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      suspended: true,
      appealUrl: null,
      appealHelpLinks: [{ description: 'Appeal suspension', url: appealUrl }],
      loadCodeAssistStatus: 403,
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      suspended: true,
      appealUrl: null,
      appealHelpLinks: [],
    });
    wb.mockGoogle.updateQuotaByEmail(gamma.email, { genericForbidden: true });

    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 1. Wide + 240px Sidebar assertions across all 3 blocked flavors + tier preservation
    const hero = sidebar.locator('.hero-card');
    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    const standbyGamma = sidebar.locator('.standby-card[data-account-id="acc-gamma"]');

    await expect(hero.locator('.tier-pill')).toHaveText('Ultra');
    await expect(hero.locator('.err-full')).toHaveText('Account suspended · Appeal required');
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Appeal');

    await expect(standbyBeta.locator('.err-full')).toHaveText('Account suspended by Google');
    await expect(standbyBeta.locator('[data-action="reauth-account"]')).toHaveText('Check');
    await expect(standbyBeta.locator('[data-action="reauth-account"]')).toHaveAttribute(
      'aria-label',
      `Check account status for ${beta.email}`,
    );

    await expect(standbyGamma.locator('.err-full')).toHaveText(
      'Access forbidden · Re-authentication required',
    );
    await expect(standbyGamma.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    // Unhealthy-active warning toast (with Auto-Switch OFF) must state suspended — NEVER "quota is low (0%)"
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity account ${alpha.email} is suspended by Google.` })
        .first(),
    ).toBeVisible({ timeout: 8_000 });

    // 240px Narrow check
    await wb.setSidebarWidth(240);
    await expect(hero.locator('.err-short')).toBeVisible();
    await expect(hero.locator('.err-short')).toHaveText('Account suspended');
    await expect(standbyBeta.locator('.err-short')).toBeVisible();
    await expect(standbyBeta.locator('.err-short')).toHaveText('Account suspended');
    await expect(standbyGamma.locator('.err-short')).toBeVisible();
    await expect(standbyGamma.locator('.err-short')).toHaveText('Access forbidden');
    const narrowOverflow = await sidebar.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
    );
    expect(narrowOverflow).toBe(false);
    await wb.setSidebarWidth(320);

    // 2. Status Bar (`Suspended`) + Hover SVG (`Account Suspended`) + QuickPick rows parity
    const suspendedBar = page.locator('.statusbar-item').filter({ hasText: 'Suspended' }).first();
    await expect(suspendedBar).toBeVisible();
    const suspendedSvg = await wb.readStatusBarHoverSvg(suspendedBar);
    expect(suspendedSvg.svg).toContain('Account Suspended');
    expect(suspendedSvg.svg).toContain('Ultra');

    await suspendedBar.click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({ hasText: alpha.email }).first(),
    ).toContainText('Select to open appeal page');
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({ hasText: beta.email }).first(),
    ).toContainText('Select to check status');
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({ hasText: gamma.email }).first(),
    ).toContainText('Access Forbidden');
    await page.keyboard.press('Escape');

    // 3. Clicking [Appeal] opens exact Google Help appeal page + `Copy Appeal URL` writes clipboard
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    wb.clearSandboxClipboard();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect.poll(() => wb.readOpenedUrls().map((u) => u.url)).toEqual([appealUrl]);
    await clickNotificationButton(
      wb,
      page,
      `Account ${alpha.email} is suspended by Google`,
      'Copy Appeal URL',
    );
    await expect.poll(() => wb.readSandboxClipboard(), { timeout: 8_000 }).toBe(appealUrl);

    // 4. Clicking [Check] on suspended Beta (no appealUrl) opens NOTHING -> unban + `Refresh Status` heals Beta!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    await standbyBeta.locator('[data-action="reauth-account"]').click();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Account ${beta.email} is suspended by Google (ToS violation or account disabled).` })
        .first(),
    ).toBeVisible({ timeout: 10_000 });
    expect(wb.readOpenedUrls()).toEqual([]);

    wb.mockGoogle.updateQuotaByEmail(beta.email, { suspended: false, appealUrl: undefined });
    await clickNotificationButton(
      wb,
      page,
      `Account ${beta.email} is suspended by Google`,
      'Refresh Status',
    );
    await expect(standbyBeta).not.toHaveClass(/is-blocked/);
    await expect(standbyBeta.locator('.pool-gemini .meter-pct').first()).toHaveText('91%');

    // 5. Generic 403 (`Access Forbidden`) as Active Hero across Status Bar (`Forbidden`), Hover SVG, & OAuth Recovery
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      suspended: false,
      appealHelpLinks: undefined,
      loadCodeAssistStatus: undefined,
      genericForbidden: true,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(hero.locator('.err-full')).toHaveText(
      'Access forbidden · Re-authentication required',
    );
    const forbiddenBar = page.locator('.statusbar-item').filter({ hasText: 'Forbidden' }).first();
    await expect(forbiddenBar).toBeVisible();
    const forbiddenSvg = await wb.readStatusBarHoverSvg(forbiddenBar);
    expect(forbiddenSvg.svg).toContain('Access Forbidden · Re-authentication required');

    wb.mockGoogle.updateQuotaByEmail(alpha.email, { genericForbidden: false });
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(alpha.refreshToken);
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(
      wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url,
    );
    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('95%');

    // 6. Auto-Switch Failover Completeness: rotates off `validationBlocked` Alpha, skips `suspended` Beta & `genericForbidden` Gamma -> lands on healthy Delta!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { validationBlocked: true });
    wb.mockGoogle.updateQuotaByEmail(beta.email, { suspended: true });
    wb.mockGoogle.updateQuotaByEmail(gamma.email, { genericForbidden: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    await expect(hero.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );

    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(deltaEmail);
    await expect(sidebar.locator('.hero-card .pool-gemini .meter-pct').first()).toHaveText('81%');
  });

  e2e('S8 (400 invalid_grant): 5-surface parity (Hero, Standby, StatusBar, Hover SVG, QuickPick) and OAuth PKCE recovery', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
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

    const nowSec = Math.floor(Date.now() / 1000);
    const expirePatchPath = path.join(wb.sandboxRoot, 'expire-alpha.json');
    fs.writeFileSync(
      expirePatchPath,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: nowSec,
        profiles: [
          {
            id: 'acc-alpha',
            email: alpha.email,
            display_name: alpha.name,
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: '',
                refresh_token: alpha.refreshToken,
                expires_in: 3600,
                expires_at: nowSec - 180,
                token_type: 'Bearer',
              },
            },
            quota: null,
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: nowSec - 600,
            last_used: nowSec,
          },
        ],
      }),
      'utf8',
    );
    wb.invokeCoreCliJson(['import-backup', '--in', expirePatchPath]);

    wb.mockGoogle.updateQuotaByEmail(alpha.email, { revokedGrant: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Hero Card, Status Bar (`Re-auth`), Hover SVG, & QuickPick parity
    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.err-full')).toHaveText(
      'Session expired · Re-authentication required',
    );
    const reauthBar = page.locator('.statusbar-item').filter({ hasText: 'Re-auth' }).first();
    await expect(reauthBar).toBeVisible();
    const reauthSvg = await wb.readStatusBarHoverSvg(reauthBar);
    expect(reauthSvg.svg).toContain('Session Expired · Re-authentication required');

    await reauthBar.click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const alphaQp = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: alpha.email })
      .first();
    await expect(alphaQp).toContainText('Session Expired');
    await expect(alphaQp).toContainText('Session expired · Select to re-authenticate via Google OAuth');
    await page.keyboard.press('Escape');

    // Switch to Beta so Alpha moves to Standby -> verify Standby Card parity for S8
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    const standbyAlpha = sidebar.locator('.standby-card[data-account-id="acc-alpha"]');
    await expect(standbyAlpha.locator('.err-full')).toHaveText(
      'Session expired · Re-authentication required',
    );

    // Closed-loop recovery via Standby [Verify] -> OAuth PKCE loopback
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(alpha.refreshToken);
    await standbyAlpha.locator('[data-action="reauth-account"]').click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const authUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(authUrl);

    await expect(standbyAlpha).not.toHaveClass(/is-blocked/);
    await expect(standbyAlpha.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
  });

  e2e('S6/S8 seams: invalid_grant / token-error precedence over stale validation_url preserving Unified OAuth channel, verifyInFlight double-click dedupe & tampered vault URL stripping', async ({
    wb,
    page,
    sidebar,
  }) => {
    const unifiedToken = '1//0gE2EUnifiedStaleValToken55555555555555555';
    const unifiedEmail = 'unified.revoked@corp.example';
    const dedupeToken = '1//0gE2EDedupeDelayAccountToken66666666666666';
    const dedupeEmail = 'dedupe.verify@gmail.com';
    const tamperedToken = '1//0gE2ETamperedVaultUrlToken9999999999999999';
    const tamperedEmail = 'tampered.vault@gmail.com';

    const staleUrl = 'https://accounts.google.com/v3/signin/continue?plt=STALE_MUST_NOT_OPEN';
    const dedupeUrl = 'https://accounts.google.com/v3/signin/continue?plt=DEDUPE_ONLY_ONCE';

    await wb.seedAccounts(
      [
        {
          id: 'acc-unified-revoked',
          email: unifiedEmail,
          preferredTrack: 'unified',
          refreshToken: unifiedToken,
          accessToken: '',
          expiresAtOffsetSec: -240,
          tier: 'Google AI Ultra',
          validationBlocked: true,
          validationUrl: staleUrl,
          isForbidden: true,
          forbiddenReason: 'VALIDATION_REQUIRED',
        },
        {
          id: 'acc-dedupe',
          email: dedupeEmail,
          preferredTrack: 'standard',
          refreshToken: dedupeToken,
          tier: 'Free',
          validationBlocked: true,
          validationUrl: dedupeUrl,
          isForbidden: true,
          forbiddenReason: 'VALIDATION_REQUIRED',
        },
        {
          id: 'acc-tampered',
          email: tamperedEmail,
          preferredTrack: 'standard',
          refreshToken: tamperedToken,
          tier: 'Free',
          validationBlocked: true,
          validationUrl: 'https://evil.example/phish',
          isForbidden: true,
          forbiddenReason: 'VALIDATION_REQUIRED',
          totalOutage: true,
        },
      ],
      dedupeEmail,
      { skipInitialRefresh: true },
    );

    // 1. Tampered disk vault URL defense-in-depth: CLI DTO strips `https://evil.example/phish` & [Verify] opens NOTHING
    const listedBefore = wb.invokeCoreCliJson<{ accounts: RedactedListAccount[] }>(['list']);
    const tamperedDto = listedBefore.accounts.find((a) => a.id === 'acc-tampered');
    expect(tamperedDto?.validation_blocked).toBe(true);
    expect(tamperedDto?.validation_url).toBeUndefined();

    const standbyTampered = sidebar.locator('.standby-card[data-account-id="acc-tampered"]');
    await expect(standbyTampered.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );
    wb.clearOpenedUrls();
    await standbyTampered.locator('[data-action="reauth-account"]').click();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: 'did not provide a direct verification link' })
        .first(),
    ).toBeVisible({ timeout: 10_000 });
    expect(wb.readOpenedUrls()).toEqual([]);

    // 2. Concurrent double-click deduplication (`verifyInFlight`): delayed 450ms CloudCode response -> strictly 1 request & 1 openExternal!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(dedupeEmail, {
      validationBlocked: true,
      validationUrl: dedupeUrl,
      quotaSummaryDelayMs: 450,
    });
    wb.clearOpenedUrls();
    wb.mockGoogle.clearRequestLog();

    const dedupeBtn = sidebar.locator('.hero-card [data-action="reauth-account"]');
    await dedupeBtn.evaluate((el) => {
      (el as HTMLButtonElement).click();
      (el as HTMLButtonElement).click();
    });

    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([dedupeUrl]);
    // Give any rogue duplicate request time to settle and assert strictly 1 summary call & 1 browser open
    await new Promise((r) => setTimeout(r, 600));
    const dedupeSummaryCalls = wb.mockGoogle
      .getRequestLog()
      .filter((r) => r.pathname === '/v1internal:retrieveUserQuotaSummary' && r.email === dedupeEmail);
    expect(dedupeSummaryCalls).toHaveLength(1);
    expect(wb.readOpenedUrls().map((u) => u.url)).toEqual([dedupeUrl]);

    // 3. `400 invalid_client` / token rejection takes precedence over stale `validation_url` AND preserves Unified channel (`884354919052-`)!
    wb.mockGoogle.updateQuotaByEmail(unifiedEmail, {
      validationBlocked: false,
      tokenError: { status: 400, error: 'invalid_client', description: 'Client grant rejected' },
    });
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(unifiedToken);

    const standbyUnified = sidebar.locator('.standby-card[data-account-id="acc-unified-revoked"]');
    await standbyUnified.locator('[data-action="reauth-account"]').click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const opened = wb.readOpenedUrls().map((u) => u.url);
    expect(opened.some((u) => u.includes('STALE_MUST_NOT_OPEN'))).toBe(false);
    const authUrl = opened.find((u) => u.includes('/o/oauth2/v2/auth'))!;
    const parsedAuth = new URL(authUrl);
    expect(parsedAuth.searchParams.get('client_id') || '').toMatch(/^884354919052-/);

    // Complete loopback OAuth with follow-up CloudCode outage -> proves `upsert_grant` cleared `quota.is_forbidden`!
    wb.mockGoogle.updateQuotaByEmail(unifiedEmail, { totalOutage: true });
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(authUrl);
    await expect(standbyUnified).not.toHaveClass(/is-blocked/);
    await expect(standbyUnified.locator('.pool-gemini .meter-pct').first()).toHaveText('85%');
  });

  e2e('S4 (quota: null & 503 fetchAvailableModels fallback): renders unhydrated placeholder, then hydrates both Hero & Standby via models fallback', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          displayName: alpha.name,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
          claude5h: alpha.claude5h,
          claude7d: alpha.claude7d,
          omitQuota: true,
          totalOutage: true,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          displayName: beta.name,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: beta.gemini5h,
          gemini7d: beta.gemini7d,
          claude5h: beta.claude5h,
          claude7d: beta.claude7d,
          omitQuota: true,
          totalOutage: true,
        },
      ],
      alpha.email,
    );

    await expect(sidebar.locator('.hero-card')).toContainText('Waiting for quota data…');
    await expect(sidebar.locator('.standby-card[data-account-id="acc-beta"]')).toContainText(
      'Waiting for quota data…',
    );
    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: — · 7d: —' }).first(),
    ).toBeVisible();

    wb.mockGoogle.updateQuotaByEmail(alpha.email, { totalOutage: false, summaryStatus503: true });
    wb.mockGoogle.updateQuotaByEmail(beta.email, { totalOutage: false, summaryStatus503: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(sidebar.locator('.hero-card .pool-gemini .meter-pct').first()).toHaveText('92%');
    await expect(
      sidebar.locator('.standby-card[data-account-id="acc-beta"] .pool-gemini .meter-pct').first(),
    ).toHaveText('86%');
  });

  e2e('S3 (Untracked External Session): displays Untracked Hero Card with [Save] CTA and captures into Vault on click', async ({
    wb,
    sidebar,
  }) => {
    const gamma = DEFAULT_MOCK_ACCOUNTS[2];
    const geminiDir = path.join(wb.sandboxRoot, 'home', '.gemini');
    fs.mkdirSync(geminiDir, { recursive: true });
    fs.writeFileSync(
      path.join(geminiDir, 'jetski-standalone-oauth-token'),
      JSON.stringify({
        token: {
          access_token: 'ya29.untracked_gamma_live',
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
      JSON.stringify({ active: gamma.email, old: [] }),
      'utf8',
    );

    await wb.startFakeHub({
      activeEmail: gamma.email,
      gemini5hFraction: 0.44,
      claude5hFraction: 0.35,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.hero-email')).toHaveText(gamma.email);
    const saveBtn = hero.locator('[data-action="capture-current"]');
    await expect(saveBtn).toBeVisible();
    await expect(saveBtn).toHaveText('Save');

    await saveBtn.click();
    await expect(hero.locator('[data-action="copy-account-token"]')).toBeVisible();
    await expect(hero.locator('[data-action="capture-current"]')).toHaveCount(0);
  });
});
