import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

e2e.describe('09 — Degraded Account States (S3..S8), 5-Surface Parity & Closed-Loop Recovery', () => {
  e2e('S6 (403 VALIDATION_REQUIRED): renders cause-specific copy across Hero, Standby, Status Bar & QuickPick, opens validation_url on [Verify], and recovers without 403 loop', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const alphaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=alpha';
    const betaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=beta';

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

    // 1. Trigger authentic Google RPC ErrorInfo `VALIDATION_REQUIRED` on BOTH Active (Hero) & Non-Active (Standby)
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: alphaValidationUrl,
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: true,
      validationUrl: betaValidationUrl,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 2. Hero Card + Standby Card parity: NEVER collapses into "Session expired"
    const hero = sidebar.locator('.hero-card');
    const standby = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await expect(hero.locator('.err-full')).toHaveText('Validation required · Verify Google account');
    await expect(hero.locator('.err-short')).toHaveText('Validation required');
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    await expect(standby.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );
    await expect(standby.locator('.err-short')).toHaveText('Validation required');
    await expect(standby.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    // 3. Status Bar & QuickPick parity
    const statusBar = page.locator('.statusbar-item').filter({ hasText: 'Verify' }).first();
    await expect(statusBar).toBeVisible();
    await statusBar.click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({ hasText: alpha.email }).first(),
    ).toContainText('Validation Required');
    await page.keyboard.press('Escape');

    // 4. Closed-Loop CTA click: [Verify] opens Google's `validation_url` (NOT blind OAuth `/o/oauth2/v2/auth`)
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([alphaValidationUrl]);

    // 5. Simulate user completing Google challenge in browser -> clicking [Verify] re-checks live status & heals cleanly!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: false,
      validationUrl: undefined,
    });
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();

    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
    await expect(
      page.locator('.statusbar-item').filter({ hasText: '5h: 92% · 7d: 88%' }).first(),
    ).toBeVisible();
    // Zero spurious browser opens once live status reports unlocked
    expect(wb.readOpenedUrls()).toEqual([]);
    await wb.saveEvidenceScreenshot('09-validation-required-closed-loop-recovered');
  });

  e2e('S7 (403 TOS_VIOLATION & generic 403): distinguishes Suspended vs Access Forbidden, opens appeal_url, and Auto-Switches off unhealthy active skipping forbidden standby', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta, gamma] = DEFAULT_MOCK_ACCOUNTS;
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
      ],
      alpha.email,
    );

    // Alpha becomes TOS_VIOLATION suspended, Beta becomes generic 403 SUBSCRIPTION_REQUIRED, Gamma stays healthy
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { suspended: true, appealUrl });
    wb.mockGoogle.updateQuotaByEmail(beta.email, { genericForbidden: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    const hero = sidebar.locator('.hero-card');
    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await expect(hero.locator('.err-full')).toHaveText('Account suspended · Appeal required');
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Appeal');
    await expect(standbyBeta.locator('.err-full')).toHaveText(
      'Access forbidden · Re-authentication required',
    );
    await expect(standbyBeta.locator('[data-action="reauth-account"]')).toHaveText('Re-auth');
    await expect(
      page.locator('.statusbar-item').filter({ hasText: 'Suspended' }).first(),
    ).toBeVisible();

    // Clicking [Appeal] opens exact Google appeal page
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect.poll(() => wb.readOpenedUrls().map((u) => u.url)).toEqual([appealUrl]);

    // Enabling Auto-Switch MUST rotate away from suspended Alpha AND skip forbidden Beta -> lands on Gamma!
    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(gamma.email);
  });

  e2e('S8 (400 invalid_grant): persists Session Expired across surfaces instead of stale quota and recovers via OAuth PKCE re-auth', async ({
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

    // Expire Alpha's cached access_token in Vault so the next async refreshAll must hit `/token`,
    // where `revokedGrant: true` returns RFC 6749 `400 invalid_grant`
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

    // Hero Card & Status Bar must reflect Session Expired (NOT stale 92% healthy quota!)
    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.err-full')).toHaveText(
      'Session expired · Re-authentication required',
    );
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Re-auth');
    await expect(
      page.locator('.statusbar-item').filter({ hasText: 'Re-auth' }).first(),
    ).toBeVisible();

    // Switch to Beta so Alpha moves to Standby -> verify Standby Card parity for S8 as well!
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    const standbyAlpha = sidebar.locator('.standby-card[data-account-id="acc-alpha"]');
    await expect(standbyAlpha.locator('.err-full')).toHaveText(
      'Session expired · Re-authentication required',
    );
    await expect(standbyAlpha.locator('[data-action="reauth-account"]')).toHaveText('Re-auth');

    // Closed-loop recovery: clicking [Re-auth] on revoked Alpha launches OAuth PKCE -> complete loopback callback -> heals!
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

    // Standby Alpha must exit `.is-blocked` and hydrate real Gemini quota meter!
    await expect(standbyAlpha).not.toHaveClass(/is-blocked/);
    await expect(standbyAlpha.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
  });

  e2e('S4 (quota: null & 503 fetchAvailableModels fallback): renders unhydrated placeholder, then hydrates both Hero & Standby via models fallback', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    // Seed with `omitQuota: true` during a simulated total CloudCode 503 outage -> `quota` stays `null` (S4)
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

    // Primary `retrieveUserQuotaSummary` stays HTTP 503 while secondary `fetchAvailableModels` recovers (200) ->
    // `synthesize_groups_from_models` hydrates BOTH Hero & Standby!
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

    // Click [Save] -> captures untracked session into Vault and transitions Hero Card to tracked S1 ([⋯] Overflow Menu)
    await saveBtn.click();
    await expect(hero.locator('[data-action="toggle-card-menu"]')).toBeVisible();
    await expect(hero.locator('[data-action="capture-current"]')).toHaveCount(0);
  });

  e2e('PR #27 Gaps 1, 2 & 6: drives QuickPick blocked-row selection, Standby [Verify]/[Appeal], Status Bar Hover SVG, and all 3 notification toast CTAs (Copy URL, Refresh Status, Re-authenticate OAuth)', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const alphaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=alpha-qp';
    const betaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=beta-standby';
    const alphaAppealUrl = 'https://support.google.com/accounts/contact/disabled2?acct=alpha-qp';
    const betaAppealUrl = 'https://support.google.com/accounts/contact/disabled2?acct=beta-standby';

    const dismissStatusBarHover = async () => {
      // Clicking a Status Bar item focuses `<a class="statusbar-item-label">` inside `.part.statusbar`.
      // On Windows Electron, closing QuickPick restores focus back to that Status Bar anchor, which
      // pins a keyboard-focus `.monaco-hover` right over notification toast buttons until blurred.
      await page.evaluate(() => {
        const el = document.activeElement as HTMLElement | null;
        if (el?.closest('.part.statusbar')) {
          el.blur();
        }
      });
      await page.mouse.move(240, 80);
      await page.mouse.move(12, 12);
      await expect(
        page
          .locator(
            '.context-view .monaco-hover, .context-view img[src^="data:image/svg+xml;base64,"]',
          )
          .first(),
      )
        .toBeHidden({ timeout: 3_000 })
        .catch(() => undefined);
    };

    const ensureNotificationButtonVisible = async (
      textNeedle: string,
      buttonLabel: string,
    ) => {
      // Dismiss any lingering or focus-pinned Status Bar hover tooltip so it cannot intercept
      // pointer events on notification toast buttons rendered directly above the Status Bar.
      await dismissStatusBarHover();

      const btn = page
        .locator('.notification-list-item')
        .filter({ hasText: textNeedle })
        .locator('a.monaco-button, .monaco-button')
        .filter({ hasText: buttonLabel })
        .first();
      if (!(await btn.isVisible().catch(() => false))) {
        await wb.executeCommand('notifications.showList').catch(() => undefined);
      }
      if (!(await btn.isVisible().catch(() => false))) {
        await page.locator('#status\\.notifications').click().catch(() => undefined);
        await dismissStatusBarHover();
      }
      await expect(btn).toBeVisible();
      return btn;
    };

    const readStatusBarHoverSvg = async (labelNeedle: string): Promise<string> => {
      const statusBar = page.locator('.statusbar-item').filter({ hasText: labelNeedle }).first();
      await expect(statusBar).toBeVisible();
      return (await wb.readStatusBarHoverSvg(statusBar)).svg;
    };

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          preferredTrack: 'unified',
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          preferredTrack: 'unified',
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.86,
          gemini7d: 0.91,
        },
      ],
      alpha.email,
    );

    // 1. Trigger VALIDATION_REQUIRED on BOTH Hero Alpha & Standby Beta
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: alphaValidationUrl,
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: true,
      validationUrl: betaValidationUrl,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 2. Live Status Bar Hover Tooltip SVG must show exact PR #27 validation status copy
    const verifyHoverSvg = await readStatusBarHoverSvg('Verify');
    expect(verifyHoverSvg).toContain('Validation Required · Verify Google account');

    // 3. QuickPick blocked-row selection (`choice.action === 'reauth'` -> `verifyOrReauthAccount`)
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    const verifyStatusBar = page.locator('.statusbar-item').filter({ hasText: 'Verify' }).first();
    await verifyStatusBar.click();
    await page.mouse.move(10, 10);
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const alphaQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: alpha.email })
      .first();
    await expect(alphaQpRow).toContainText('Google requires verification · Select to verify in browser');
    await alphaQpRow.click();

    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([alphaValidationUrl]);

    // 4. Toast action #1: `Copy Verification URL` copies exact `validation_url` into sandbox clipboard
    const copyVerifyBtn = await ensureNotificationButtonVisible(
      `Google requires account verification for ${alpha.email}`,
      'Copy Verification URL',
    );
    await copyVerifyBtn.click();
    await expect.poll(() => wb.readSandboxClipboard()).toBe(alphaValidationUrl);

    // 5. Direct Standby Card `[Verify]` click + Toast action #2: `Refresh Status` heals Standby Beta
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await standbyBeta.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([betaValidationUrl]);

    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: false,
      validationUrl: undefined,
    });
    const refreshStatusBtn = await ensureNotificationButtonVisible(
      `Google requires account verification for ${beta.email}`,
      'Refresh Status',
    );
    await refreshStatusBtn.click();
    await expect(standbyBeta).not.toHaveClass(/is-blocked/);
    await expect(standbyBeta.locator('.pool-gemini .meter-pct').first()).toHaveText('86%');

    // 6. Switch both to TOS_VIOLATION (`appeal_url`) -> Hover SVG, QuickPick click, Copy Appeal URL, Standby [Appeal], and Toast `Re-authenticate (OAuth)`!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: false,
      validationUrl: undefined,
      suspended: true,
      appealUrl: alphaAppealUrl,
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      suspended: true,
      appealUrl: betaAppealUrl,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    const suspendedHoverSvg = await readStatusBarHoverSvg('Suspended');
    expect(suspendedHoverSvg).toContain('Account Suspended');

    // QuickPick click on suspended Alpha opens `alphaAppealUrl`
    wb.clearOpenedUrls();
    await page.locator('.statusbar-item').filter({ hasText: 'Suspended' }).first().click();
    await page.mouse.move(10, 10);
    await expect(qpWidget).toBeVisible();
    const alphaAppealRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: alpha.email })
      .first();
    await expect(alphaAppealRow).toContainText('Account suspended by Google · Select to open appeal page');
    await alphaAppealRow.click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([alphaAppealUrl]);

    // Toast `Copy Appeal URL` copies exact `alphaAppealUrl`
    const copyAppealBtn = await ensureNotificationButtonVisible(
      `Account ${alpha.email} is suspended by Google`,
      'Copy Appeal URL',
    );
    await copyAppealBtn.click();
    await expect.poll(() => wb.readSandboxClipboard()).toBe(alphaAppealUrl);

    // Direct Standby Card `[Appeal]` click on Beta -> then click `Re-authenticate (OAuth)` toast button to launch OAuth PKCE on Beta's preferred `unified` channel!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    await expect(standbyBeta.locator('[data-action="reauth-account"]')).toHaveText('Appeal');
    await standbyBeta.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([betaAppealUrl]);

    wb.clearOpenedUrls();
    wb.mockGoogle.updateQuotaByEmail(beta.email, { suspended: false, appealUrl: undefined });
    wb.mockGoogle.setNextOAuthLoginAccount(beta.refreshToken);
    const reauthOAuthBtn = await ensureNotificationButtonVisible(
      `Account ${beta.email} is suspended by Google`,
      'Re-authenticate (OAuth)',
    );
    await reauthOAuthBtn.click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const oauthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    // Unified-only Beta must authorize using the Unified OAuth client_id (`884354919052`), NOT hardcoded Standard!
    expect(oauthUrl).toContain('884354919052');
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(oauthUrl);

    await expect(standbyBeta).not.toHaveClass(/is-blocked/);
    await expect(standbyBeta.locator('.pool-gemini .meter-pct').first()).toHaveText('86%');
  });

  e2e('PR #27 Gap 3: strips phishing/insecure validation_url & appeal_url, renders [Check] fallback button & copy, and blocks openExternal on click', async ({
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

    // Inject hostile phishing `validation_url` (non-google.com host) and insecure `http://` `appeal_url`
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: 'https://evil-phish.example.com/google.com?verify=1',
    });
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      suspended: true,
      appealUrl: 'http://accounts.google.com/insecure-downgrade-appeal',
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // Rust `sanitize_google_action_url` + `protocol.rs` MUST strip both hostile URLs completely
    const listed = wb.invokeCoreCliJson<{
      accounts: Array<{ id: string; validation_url?: string; appeal_url?: string }>;
    }>(['list']);
    expect(listed.accounts.find((a) => a.id === 'acc-alpha')?.validation_url).toBeUndefined();
    expect(listed.accounts.find((a) => a.id === 'acc-beta')?.appeal_url).toBeUndefined();

    // Standby Beta without valid `appeal_url` MUST show `"Account suspended by Google"` & `[Check]` button (NOT `[Appeal]`)
    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await expect(standbyBeta.locator('.err-full')).toHaveText('Account suspended by Google');
    await expect(standbyBeta.locator('.err-short')).toHaveText('Account suspended');
    const checkBtn = standbyBeta.locator('[data-action="reauth-account"]');
    await expect(checkBtn).toHaveText('Check');
    await expect(checkBtn).toHaveAttribute('aria-label', `Check account status for ${beta.email}`);

    // Clicking `[Verify]` on Alpha (phishing URL stripped) MUST open 0 external URLs and display missing-link warning toast
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    await sidebar.locator('.hero-card [data-action="reauth-account"]').click();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: 'did not provide a direct verification link' })
        .first(),
    ).toBeVisible();
    expect(wb.readOpenedUrls()).toEqual([]);

    // Clicking `[Check]` on Standby Beta MUST open 0 external URLs and display suspension fallback toast
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    await checkBtn.click();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: 'is suspended by Google (ToS violation or account disabled)' })
        .first(),
    ).toBeVisible();
    expect(wb.readOpenedUrls()).toEqual([]);

    // QuickPick detail for Beta without valid `appeal_url` MUST say `Select to check status`, and clicking it opens 0 URLs
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    await page.locator('.statusbar-item').filter({ hasText: 'Verify' }).first().click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    const betaQpRow = qpWidget
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: beta.email })
      .first();
    await expect(betaQpRow).toContainText('Account suspended by Google · Select to check status');
    await betaQpRow.click();
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: 'is suspended by Google (ToS violation or account disabled)' })
        .first(),
    ).toBeVisible();
    expect(wb.readOpenedUrls()).toEqual([]);
  });

  e2e('PR #27 Gaps 4 & 7: enforces verifyInFlight single-flight concurrency guard and pivots validation_blocked + invalid_grant crossover to OAuth PKCE', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const alphaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=singleflight';
    const betaValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&acct=crossover-beta';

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
      ],
      alpha.email,
    );

    // 1. Concurrent `verifyInFlight` guard (Gap 7): 3 rapid clicks on `[Verify]` during 400ms latency -> strictly 1 `openExternal`!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: alphaValidationUrl,
      quotaDelayMs: 400,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    wb.clearOpenedUrls();
    const heroVerifyBtn = sidebar.locator('.hero-card [data-action="reauth-account"]');
    await Promise.all([
      heroVerifyBtn.click(),
      heroVerifyBtn.click({ force: true }),
      heroVerifyBtn.click({ force: true }),
    ]);
    await expect
      .poll(() => wb.readOpenedUrls().length, { timeout: 10_000 })
      .toBeGreaterThanOrEqual(1);
    await new Promise((r) => setTimeout(r, 700));
    expect(wb.readOpenedUrls().map((u) => u.url)).toEqual([alphaValidationUrl]);

    // 2. `validation_blocked` + `400 invalid_grant` crossover (Gap 4):
    //    Import Beta with `validation_blocked: true`, persisted `validation_url`, AND expired `access_token` while `revokedGrant: true`
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { quotaDelayMs: 0 });
    wb.mockGoogle.registerAccount({
      ...beta,
      validationBlocked: true,
      validationUrl: betaValidationUrl,
      revokedGrant: true,
    });
    const nowSec = Math.floor(Date.now() / 1000);
    const crossoverPath = path.join(wb.sandboxRoot, 'crossover-beta.json');
    fs.writeFileSync(
      crossoverPath,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: nowSec,
        profiles: [
          {
            id: 'acc-beta',
            email: beta.email,
            display_name: beta.name,
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: '',
                refresh_token: beta.refreshToken,
                expires_in: 3600,
                expires_at: nowSec - 180,
                token_type: 'Bearer',
              },
            },
            quota: {
              subscription_tier: beta.tier,
              last_updated: nowSec - 120,
              is_forbidden: true,
              forbidden_reason: 'VALIDATION_REQUIRED',
              models: [],
              groups: [],
            },
            disabled: false,
            banned: false,
            validation_blocked: true,
            validation_url: betaValidationUrl,
            appeal_url: null,
            created_at: nowSec - 600,
            last_used: nowSec - 60,
          },
        ],
      }),
      'utf8',
    );
    wb.invokeCoreCliJson(['import-backup', '--in', crossoverPath]);
    await wb.refreshLocalOnly();

    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');
    await expect(standbyBeta.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );

    // Clicking `[Verify]` hits `/token` -> `400 invalid_grant` -> `looksLikeOAuthTokenRefreshFailure` MUST pivot to OAuth PKCE
    // (NOT open the stale `betaValidationUrl`!)
    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount(beta.refreshToken);
    await standbyBeta.locator('[data-action="reauth-account"]').click();

    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const opened = wb.readOpenedUrls().map((u) => u.url);
    expect(opened).not.toContain(betaValidationUrl);

    // Complete loopback OAuth -> clears `validation_blocked` & `validation_url` in Vault and heals Standby Beta!
    wb.mockGoogle.updateQuotaByEmail(beta.email, {
      validationBlocked: false,
      validationUrl: undefined,
    });
    const oauthUrl = opened.find((u) => u.includes('/o/oauth2/v2/auth'))!;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(oauthUrl);

    await expect(standbyBeta).not.toHaveClass(/is-blocked/);
    await expect(standbyBeta.locator('.pool-gemini .meter-pct').first()).toHaveText('86%');
    const afterList = wb.invokeCoreCliJson<{
      accounts: Array<{ id: string; validation_blocked: boolean; validation_url?: string }>;
    }>(['list']);
    const healedBeta = afterList.accounts.find((a) => a.id === 'acc-beta');
    expect(healedBeta?.validation_blocked).toBe(false);
    expect(healedBeta?.validation_url).toBeUndefined();
  });

  e2e('PR #27 Gap 5: freshly added quota=null account handles first-poll 403 via google.rpc.Help links & validation_learn_more_url, then clears stale validation_url on 503->fetchAvailableModels recovery', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    const helpVerifyUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=HelpLinkVerify';
    const learnMoreUrl = 'https://support.google.com/gemini/answer/validation-learn-more';

    // Configure Alpha to return `403 VALIDATION_REQUIRED` with `google.rpc.Help` `links[]` BEFORE adding Alpha (`quota: null`)
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrlMode: 'help_links',
      validationUrl: helpVerifyUrl,
    });

    // Add brand-new account via real `addAccountByToken` QuickInput (initial `quota` is `null`!)
    await sidebar.locator('[data-action="add-account-by-token"]').click();
    const tokenInput = page.locator('.quick-input-widget input.input');
    await expect(tokenInput).toBeVisible();
    await tokenInput.fill(alpha.refreshToken);
    await tokenInput.press('Enter');

    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.hero-email')).toHaveText(alpha.email, { timeout: 15_000 });
    await expect(hero.locator('.err-full')).toHaveText('Validation required · Verify Google account');

    // Clicking `[Verify]` must open the exact `Verify your account` URL from `google.rpc.Help.links[]` (not generic policy link!)
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([helpVerifyUrl]);

    // Switch upstream response to `metadata.validation_learn_more_url` fallback -> `[Verify]` opens `learnMoreUrl`
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrlMode: 'learn_more',
      validationUrl: learnMoreUrl,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([learnMoreUrl]);

    // Recover via `503 retrieveUserQuotaSummary -> 200 fetchAvailableModels` fallback -> clears `validation_blocked` & `validation_url`!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: false,
      validationUrl: undefined,
      summaryStatus503: true,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');
    const afterList = wb.invokeCoreCliJson<{
      accounts: Array<{ email: string; validation_blocked: boolean; validation_url?: string }>;
    }>(['list']);
    const healedAlpha = afterList.accounts.find((a) => a.email === alpha.email);
    expect(healedAlpha?.validation_blocked).toBe(false);
    expect(healedAlpha?.validation_url).toBeUndefined();
  });

  e2e('PR #29 Fixes (Hero .is-blocked/.active-dot.is-error, Auto-Switch-OFF unhealthy toast, 240px drag, loadCodeAssist 403 tier preservation & ?plt= zero-leakage)', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const validationUrlWithPlt =
      'https://accounts.google.com/signin/v2/challenge/selection?plt=SENSITIVE_E2E_PLT_TOKEN_999&flowName=GlifWebSignIn';
    const appealUrl = 'https://support.google.com/accounts/contact/disabled2?case=pr29-tier-keep';

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          preferredTrack: 'unified',
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          preferredTrack: 'unified',
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.86,
          gemini7d: 0.91,
        },
      ],
      alpha.email,
    );

    const hero = sidebar.locator('.hero-card');

    // 1. Active Hero enters VALIDATION_REQUIRED -> `.is-blocked` + `.active-dot.is-error`,
    //    Auto-Switch-OFF toast states verification required (NEVER "quota is low (0%)"),
    //    and `?plt=` verification URL query param NEVER leaks into OutputChannel `output.log`!
    wb.clearSandboxOutputLog();
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: true,
      validationUrl: validationUrlWithPlt,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(hero).toHaveClass(/is-blocked/);
    await expect(hero.locator('.active-dot')).toHaveClass(/is-error/);
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity account ${alpha.email} requires Google verification.` })
        .first(),
    ).toBeVisible({ timeout: 8_000 });
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity quota for ${alpha.email} is low` }),
    ).toHaveCount(0);

    // Real 240px narrow sidebar width drag -> `.err-short` visible + 0px horizontal overflow
    await wb.setSidebarWidth(240);
    await expect(hero.locator('.err-short')).toBeVisible();
    await expect(hero.locator('.err-short')).toHaveText('Validation required');
    const narrowOverflow = await sidebar.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
    );
    expect(narrowOverflow).toBe(false);
    await wb.setSidebarWidth(320);

    // Trigger [Verify] so logger runs, then assert zero `?plt=` / refresh-token leakage in `output.log`
    wb.clearOpenedUrls();
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([validationUrlWithPlt]);
    const outputLog = wb.readSandboxOutputLog();
    expect(outputLog).not.toContain('SENSITIVE_E2E_PLT_TOKEN_999');
    expect(outputLog).not.toContain('?plt=');
    expect(outputLog).not.toContain(alpha.refreshToken);

    // 2. Suspended account where `loadCodeAssist` ALSO returns 403 MUST preserve `Ultra` tier
    //    (never drop to `Free`) and show suspended Auto-Switch-OFF toast (not "quota is low (0%)")!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.mockGoogle.updateQuotaByEmail(alpha.email, {
      validationBlocked: false,
      validationUrl: undefined,
      suspended: true,
      appealUrl,
      loadCodeAssistStatus: 403,
    });
    // Wait out 1.5s sandbox low-quota prompt cooldown so the new suspended toast is emitted
    await new Promise((r) => setTimeout(r, 1_650));
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(hero).toHaveClass(/is-blocked/);
    await expect(hero.locator('.active-dot')).toHaveClass(/is-error/);
    await expect(hero.locator('.tier-pill')).toHaveText('Ultra');
    const suspendedBar = page.locator('.statusbar-item').filter({ hasText: 'Suspended' }).first();
    await expect(suspendedBar).toBeVisible();
    const suspendedSvg = await wb.readStatusBarHoverSvg(suspendedBar);
    expect(suspendedSvg.svg).toContain('Account Suspended');
    expect(suspendedSvg.svg).toContain('Ultra');

    await wb.executeCommand('notifications.showList').catch(() => undefined);
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Antigravity account ${alpha.email} is suspended by Google.` })
        .first(),
    ).toBeVisible({ timeout: 8_000 });
  });

  e2e('PR #29 Fixes (Generic 403 Hero + Hover SVG + OAuth recovery clearing quota.is_forbidden & 400 invalid_client OAuth fallback)', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const staleValidationUrl =
      'https://accounts.google.com/signin/v2/challenge/selection?flowName=StaleBeforeInvalidClient';

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          preferredTrack: 'unified',
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          preferredTrack: 'unified',
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: 0.86,
          gemini7d: 0.91,
        },
      ],
      alpha.email,
    );

    const hero = sidebar.locator('.hero-card');
    const standbyBeta = sidebar.locator('.standby-card[data-account-id="acc-beta"]');

    // 1. Generic 403 as active Hero Card -> `Forbidden` Status Bar + Hover SVG + `.active-dot.is-error`
    //    -> clicking `[Re-auth]` triggers interactive OAuth PKCE & clears `quota.is_forbidden` on upsert_grant!
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { genericForbidden: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(hero).toHaveClass(/is-blocked/);
    await expect(hero.locator('.active-dot')).toHaveClass(/is-error/);
    await expect(hero.locator('.err-full')).toHaveText(
      'Access forbidden · Re-authentication required',
    );
    await expect(hero.locator('[data-action="reauth-account"]')).toHaveText('Re-auth');
    const forbiddenBar = page.locator('.statusbar-item').filter({ hasText: 'Forbidden' }).first();
    await expect(forbiddenBar).toBeVisible();
    const forbiddenSvg = await wb.readStatusBarHoverSvg(forbiddenBar);
    expect(forbiddenSvg.svg).toContain('Access Forbidden');

    // Close QuickPick cleanly after inspecting active row
    await forbiddenBar.click();
    const qpWidget = page.locator('.quick-input-widget');
    await expect(qpWidget).toBeVisible();
    await expect(
      qpWidget.locator('.quick-input-list .monaco-list-row').filter({ hasText: alpha.email }).first(),
    ).toContainText('Access Forbidden');
    await wb.executeCommand('workbench.action.closeQuickOpen');
    await expect(qpWidget).toBeHidden({ timeout: 5_000 });

    // OAuth recovery clears `quota.is_forbidden` via `vault::upsert_grant` and restores normal Hero state
    wb.clearOpenedUrls();
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { genericForbidden: false });
    wb.mockGoogle.setNextOAuthLoginAccount(alpha.refreshToken);
    await hero.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().some((u) => u.url.includes('/o/oauth2/v2/auth')), {
        timeout: 12_000,
      })
      .toBe(true);
    const alphaAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(alphaAuthUrl);

    await expect(hero).not.toHaveClass(/is-blocked/, { timeout: 15_000 });
    await expect(hero.locator('.active-dot')).not.toHaveClass(/is-error/);
    await expect(hero.locator('.pool-gemini .meter-pct').first()).toHaveText('92%');

    // 2. Non-`invalid_grant` 400 token endpoint rejection (`invalid_client` -> Rust `Token endpoint rejected grant (400)`)
    //    on a previously `validation_blocked` account with an expired `access_token` pivots directly to OAuth PKCE
    //    (never opens stale `validation_url`)!
    const nowSec = Math.floor(Date.now() / 1000);
    const invalidClientSeed = path.join(wb.sandboxRoot, 'invalid-client-beta.json');
    fs.writeFileSync(
      invalidClientSeed,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: nowSec,
        profiles: [
          {
            id: 'acc-beta-expired',
            email: 'beta.expired@corp.example',
            display_name: 'Beta Expired Client',
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: '',
                refresh_token: '1//0gE2EBetaExpiredInvalidClientToken4444444444',
                expires_in: 3600,
                expires_at: nowSec - 180,
                token_type: 'Bearer',
              },
            },
            quota: {
              subscription_tier: 'Google AI Pro',
              last_updated: nowSec - 120,
              is_forbidden: true,
              forbidden_reason: 'VALIDATION_REQUIRED',
              models: [],
              groups: [],
            },
            disabled: false,
            banned: false,
            validation_blocked: true,
            validation_url: staleValidationUrl,
            appeal_url: null,
            created_at: nowSec - 600,
            last_used: nowSec - 60,
          },
        ],
      }),
      'utf8',
    );
    wb.mockGoogle.registerAccount({
      ...beta,
      email: 'beta.expired@corp.example',
      name: 'Beta Expired Client',
      refreshToken: '1//0gE2EBetaExpiredInvalidClientToken4444444444',
      validationBlocked: false,
      validationUrl: undefined,
      tokenError: {
        status: 400,
        error: 'invalid_client',
        description: 'The OAuth client was not found.',
      },
    });
    wb.invokeCoreCliJson(['import-backup', '--in', invalidClientSeed]);
    await wb.refreshLocalOnly();

    const expiredBetaCard = sidebar.locator('.standby-card[data-account-id="acc-beta-expired"]');
    await expect(expiredBetaCard.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    wb.clearOpenedUrls();
    wb.mockGoogle.setNextOAuthLoginAccount('1//0gE2EBetaExpiredInvalidClientToken4444444444');
    await expiredBetaCard.locator('[data-action="reauth-account"]').click();

    await expect
      .poll(() => wb.readOpenedUrls().some((u) => u.url.includes('/o/oauth2/v2/auth')), {
        timeout: 12_000,
      })
      .toBe(true);
    expect(wb.readOpenedUrls().some((u) => u.url === staleValidationUrl)).toBe(false);
    const betaAuthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(betaAuthUrl);

    await expect(expiredBetaCard).not.toHaveClass(/is-blocked/, { timeout: 15_000 });
    await expect(expiredBetaCard.locator('.pool-gemini .meter-pct').first()).toHaveText('86%');
    await expect(standbyBeta).toBeVisible();
  });

  e2e('New Standby Account Verification: detects loadCodeAssist ineligibleTiers VALIDATION_REQUIRED, preserves percent-encoded validationUrl, auto-heals on window focus return, and shows Standby toast with Switch to Account CTA', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha, , gamma] = DEFAULT_MOCK_ACCOUNTS;
    const encodedValidationUrl =
      'https://accounts.google.com/signin/continue?sarp=1&scc=1&continue=https%3A%2F%2Fdevelopers.google.com%2Fgemini-code-assist%2Fauth%2Fauth_success_gemini&plt=AKgnsbt%2Bqr%2Fverify%3D';

    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          preferredTrack: 'standard',
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: 0.92,
          gemini7d: 0.88,
        },
      ],
      alpha.email,
    );

    // Register a brand-new Google AI Pro account that passes OAuth & returns 200 on quotaSummary,
    // but hits `loadCodeAssist` HTTP 200 `ineligibleTiers` (`VALIDATION_REQUIRED`) before QR verification
    wb.mockGoogle.registerAccount({
      ...gamma,
      tier: 'Google AI Pro',
      tierId: 'g1-pro-tier',
      gemini5h: 1.0,
      gemini7d: 1.0,
      claude5h: 1.0,
      claude7d: 1.0,
      validationBlocked: false,
      loadCodeAssistIneligibleValidation: true,
      validationUrl: encodedValidationUrl,
    });
    wb.mockGoogle.setNextOAuthLoginAccount(gamma.refreshToken);

    // 1. Add the new account via interactive OAuth -> lands in Standby as Pro + Validation required
    wb.clearOpenedUrls();
    const oauthPromise = wb.executeCommand('antigravitySwitcher.addAccountOAuth');
    await expect
      .poll(() => wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))?.url ?? '', {
        timeout: 10_000,
      })
      .not.toBe('');
    const oauthUrl = wb.readOpenedUrls().find((u) => u.url.includes('/o/oauth2/v2/auth'))!.url;
    await wb.mockGoogle.completeLoopbackOAuthFromAuthUrl(oauthUrl);
    await oauthPromise;

    const hero = sidebar.locator('.hero-card');
    await expect(hero.locator('.hero-email')).toHaveText(alpha.email);

    const standbyGamma = sidebar
      .locator('.standby-card')
      .filter({ hasText: gamma.email })
      .first();
    await expect(standbyGamma).toHaveClass(/is-blocked/);
    await expect(standbyGamma.locator('.tier-pill')).toHaveText('Pro');
    await expect(standbyGamma.locator('.err-full')).toHaveText(
      'Validation required · Verify Google account',
    );
    await expect(standbyGamma.locator('[data-action="reauth-account"]')).toHaveText('Verify');

    // 2. Click [Verify] on Standby card -> preserves percent-encoded `continue=` and `plt=` verbatim
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    wb.clearOpenedUrls();
    await standbyGamma.locator('[data-action="reauth-account"]').click();
    await expect
      .poll(() => wb.readOpenedUrls().map((u) => u.url), { timeout: 10_000 })
      .toEqual([encodedValidationUrl]);

    // 3. Simulate switching to Chrome (window blur), completing QR verification, and returning focus to IDE
    //    WITHOUT clicking [Verify] again -> Standby card auto-heals and shows accurate Standby toast!
    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    await page.evaluate(() => {
      window.dispatchEvent(new FocusEvent('blur'));
    });
    await wb.app.evaluate(({ BrowserWindow }) => {
      for (const win of BrowserWindow.getAllWindows()) {
        win.webContents.send('vscode:onWindowBlur');
      }
    });
    await new Promise((r) => setTimeout(r, 220));
    wb.mockGoogle.updateQuotaByEmail(gamma.email, {
      loadCodeAssistIneligibleValidation: false,
      validationUrl: undefined,
    });
    wb.clearOpenedUrls();
    await page.evaluate(() => {
      window.dispatchEvent(new FocusEvent('focus'));
    });
    await wb.app.evaluate(({ BrowserWindow }) => {
      for (const win of BrowserWindow.getAllWindows()) {
        win.webContents.send('vscode:onWindowFocus');
      }
    });

    await expect(standbyGamma).not.toHaveClass(/is-blocked/, { timeout: 12_000 });
    await expect(standbyGamma.locator('.pool-gemini .meter-pct').first()).toHaveText('100%');
    await expect(hero.locator('.hero-email')).toHaveText(alpha.email);
    expect(wb.readOpenedUrls()).toEqual([]);

    // 4. Standby verification toast says "is ready on Standby." (NEVER "is now active.") and [Switch to Account] works!
    await wb.executeCommand('notifications.showList').catch(() => undefined);
    const standbyVerifiedToast = page
      .locator('.notification-list-item')
      .filter({ hasText: `Account verified: ${gamma.email} is ready on Standby.` })
      .first();
    await expect(standbyVerifiedToast).toBeVisible({ timeout: 8_000 });
    await expect(
      page
        .locator('.notification-list-item')
        .filter({ hasText: `Account verified: ${gamma.email} is now active.` }),
    ).toHaveCount(0);

    await standbyVerifiedToast.locator('a.monaco-button', { hasText: 'Switch to Account' }).click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(gamma.email, {
      timeout: 12_000,
    });
  });
});
