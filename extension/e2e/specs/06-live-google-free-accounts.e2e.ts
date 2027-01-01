import { e2eLiveGoogle, expect, getLiveGoogleTestTokens } from '../fixtures/vscode-harness';

const LIVE_TOKENS = getLiveGoogleTestTokens();

e2eLiveGoogle.describe('06 — Live Real-Google-API Free Test Accounts E2E (Optional / Secret-Gated)', () => {
  e2eLiveGoogle.skip(
    LIVE_TOKENS.length < 2,
    'Skipped: set AG_E2E_REFRESH_TOKEN_1..2 (or 1..3) in extension/.env.e2e.local or GitHub Secrets to run Live Google API E2E.',
  );

  e2eLiveGoogle(
    'adds 2-3 real Free Google accounts via VS Code QuickInput against live googleapis.com and hydrates real quotas',
    async ({ wb, page, sidebar }) => {
      const addedEmails: string[] = [];

      for (let idx = 0; idx < LIVE_TOKENS.length; idx++) {
        const token = LIVE_TOKENS[idx];
        if (idx === 0) {
          await sidebar.locator('[data-action="add-account-by-token"]').click();
        } else {
          void wb.executeCommand('antigravitySwitcher.addAccountByToken');
        }

        const input = page.locator('.quick-input-widget input.input');
        await expect(input).toBeVisible();
        await input.fill(token);
        await input.press('Enter');

        await expect(sidebar.locator('[data-account-id]')).toHaveCount(idx + 1, {
          timeout: 25_000,
        });
      }

      const emailTexts = await sidebar.locator('[data-account-id] .acct-email').allTextContents();
      for (const em of emailTexts) {
        expect(em.trim()).toContain('@');
        addedEmails.push(em.trim());
      }
      expect(new Set(addedEmails).size).toBe(LIVE_TOKENS.length);

      // Zero-secret invariant across rendered HTML
      const html = await sidebar.locator('#app').innerHTML();
      for (const token of LIVE_TOKENS) {
        expect(html).not.toContain(token);
      }

      await wb.saveEvidenceScreenshot('06-live-google-accounts-hydrated');
    },
  );

  e2eLiveGoogle(
    'performs manual switch & live FakeAgyHub-assisted Auto-Switch rotation across real Free Google accounts without burning real quota',
    async ({ wb, sidebar }) => {
      // Register all configured live Free Google accounts via sandboxed Core CLI stdin
      const liveAccounts: Array<{ id: string; email: string }> = [];
      for (const token of LIVE_TOKENS) {
        const listBefore = wb.invokeCoreCliJson<{ accounts: Array<{ id: string; email: string }> }>([
          'list',
        ]);
        void listBefore;
        void wb.executeCommand('antigravitySwitcher.addAccountByToken');
        const input = wb.page.locator('.quick-input-widget input.input');
        await expect(input).toBeVisible();
        await input.fill(token);
        await input.press('Enter');
        await expect(sidebar.locator('[data-account-id]')).toHaveCount(liveAccounts.length + 1, {
          timeout: 25_000,
        });
        const latest = wb.invokeCoreCliJson<{ accounts: Array<{ id: string; email: string }> }>([
          'list',
        ]);
        liveAccounts.length = 0;
        liveAccounts.push(...latest.accounts.map((a) => ({ id: a.id, email: a.email })));
      }

      const [firstAcc, secondAcc, thirdAcc] = liveAccounts;
      wb.invokeCoreCliJson(['switch', '--id', firstAcc.id, '--targets', 'all']);
      await wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(firstAcc.email);

      // 1. Manual switch via real Sidebar [⇄] click onto Free Account #2
      await sidebar
        .locator(`.standby-card[data-account-id="${secondAcc.id}"] [data-action="switch-account"]`)
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(secondAcc.email);

      // 2. Deterministic Live Auto-Switch back (or onto Account #3 if 3 Free accounts are provided):
      //    FakeAgyHub reports 4% live 5h quota on Free Account #2 without burning any real LLM tokens!
      await wb.startFakeHub({
        activeEmail: secondAcc.email,
        gemini5hFraction: 0.04,
        claude5hFraction: 0.04,
      });
      await wb.executeCommand('antigravitySwitcher.refreshAll');
      await sidebar.locator('[data-action="toggle-autoswitch"]').click();

      await expect
        .poll(async () => (await sidebar.locator('.hero-card .hero-email').textContent())?.trim(), {
          timeout: 20_000,
        })
        .not.toBe(secondAcc.email);

      if (thirdAcc) {
        expect([firstAcc.email, thirdAcc.email]).toContain(
          (await sidebar.locator('.hero-card .hero-email').textContent())?.trim(),
        );
      } else {
        await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(firstAcc.email);
      }

      await wb.saveEvidenceScreenshot('06-live-google-autoswitch-rotation');
    },
  );
});
