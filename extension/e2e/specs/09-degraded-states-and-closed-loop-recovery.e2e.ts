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

    // Closed-loop recovery: clicking [Verify] on revoked Alpha launches OAuth PKCE -> complete loopback callback -> heals!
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

    // Click [Save] -> captures untracked session into Vault and transitions Hero Card to tracked S1 ([🔑] Copy Token)
    await saveBtn.click();
    await expect(hero.locator('[data-action="copy-account-token"]')).toBeVisible();
    await expect(hero.locator('[data-action="capture-current"]')).toHaveCount(0);
  });
});
