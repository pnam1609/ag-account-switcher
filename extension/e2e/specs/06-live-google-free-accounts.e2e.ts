import * as fs from 'node:fs';
import * as path from 'node:path';
import { e2eLiveGoogle, expect, getLiveGoogleTestTokens } from '../fixtures/vscode-harness';

const LIVE_TOKENS = getLiveGoogleTestTokens();

async function addAllLiveAccountsViaQuickInput(
  wb: import('../fixtures/vscode-harness').WorkbenchTestController,
  sidebar: import('@playwright/test').Frame,
): Promise<Array<{ id: string; email: string }>> {
  for (let idx = 0; idx < LIVE_TOKENS.length; idx++) {
    const token = LIVE_TOKENS[idx];
    if (idx === 0) {
      await sidebar.locator('[data-action="add-account-by-token"]').click();
    } else {
      void wb.executeCommand('antigravitySwitcher.addAccountByToken');
    }

    const input = wb.page.locator('.quick-input-widget input.input');
    await expect(input).toBeVisible();
    await input.fill(token);
    await input.press('Enter');

    await expect(sidebar.locator('[data-account-id]')).toHaveCount(idx + 1, {
      timeout: 30_000,
    });
  }

  const latest = wb.invokeCoreCliJson<{ accounts: Array<{ id: string; email: string }> }>(['list']);
  return latest.accounts.map((a) => ({ id: a.id, email: a.email }));
}

e2eLiveGoogle.describe('06 — Live Real-Google-API Free Test Accounts E2E (Optional / Secret-Gated)', () => {
  e2eLiveGoogle.skip(
    LIVE_TOKENS.length < 2,
    'Skipped: set AG_E2E_REFRESH_TOKEN_1..2 (or 1..3) in extension/.env.e2e.local or GitHub Secrets to run Live Google API E2E.',
  );

  e2eLiveGoogle(
    'adds 2-3 real Free Google accounts via VS Code QuickInput against live googleapis.com and hydrates real quotas',
    async ({ wb, sidebar }) => {
      const accounts = await addAllLiveAccountsViaQuickInput(wb, sidebar);
      expect(accounts.length).toBe(LIVE_TOKENS.length);
      expect(new Set(accounts.map((a) => a.email.toLowerCase())).size).toBe(LIVE_TOKENS.length);

      // Zero-secret invariant across rendered HTML
      const html = await sidebar.locator('#app').innerHTML();
      for (const token of LIVE_TOKENS) {
        expect(html).not.toContain(token);
      }

      await wb.saveEvidenceScreenshot('06-live-google-accounts-hydrated');
    },
  );

  e2eLiveGoogle(
    'rotates manually across real Free Google accounts via Sidebar [⇄] and Status Bar QuickPick',
    async ({ wb, page, sidebar }) => {
      const accounts = await addAllLiveAccountsViaQuickInput(wb, sidebar);
      const [firstAcc, secondAcc, thirdAcc] = accounts;

      wb.invokeCoreCliJson(['switch', '--id', firstAcc.id, '--targets', 'all']);
      await wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(firstAcc.email);

      // 1. Sidebar [⇄] swap onto Free Account #2 (exchanges real refresh_token against oauth2.googleapis.com)
      await sidebar
        .locator(`.standby-card[data-account-id="${secondAcc.id}"] [data-action="switch-account"]`)
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(secondAcc.email, {
        timeout: 20_000,
      });

      // 2. Status Bar click -> QuickPick switch onto Free Account #3 (or back to #1 if 2 tokens configured)
      const nextTarget = thirdAcc ?? firstAcc;
      const statusBar = page.locator('.statusbar-item').filter({ hasText: '5h:' }).first();
      await expect(statusBar).toBeVisible();
      await statusBar.click();

      const qpRow = page
        .locator('.quick-input-list .monaco-list-row')
        .filter({ hasText: nextTarget.email })
        .first();
      await expect(qpRow).toBeVisible();
      await qpRow.click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(nextTarget.email, {
        timeout: 20_000,
      });
    },
  );

  e2eLiveGoogle(
    'auto-switches across real Free Google accounts while 3 concurrent threads are actively streaming without dropping threads or burning real quota',
    async ({ wb, sidebar }) => {
      const electronPidBefore = wb.app.process().pid;
      const accounts = await addAllLiveAccountsViaQuickInput(wb, sidebar);
      const [firstAcc, secondAcc] = accounts;

      wb.invokeCoreCliJson(['switch', '--id', firstAcc.id, '--targets', 'all']);
      await wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(firstAcc.email);

      // Seed 3 active conversation DB markers + start FakeAgyHub reporting 4% live quota on Free Account #1
      const convDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
      fs.mkdirSync(convDir, { recursive: true });
      const activeThreads = ['live-google-thread-01', 'live-google-thread-02', 'live-google-thread-03'];
      for (const cid of activeThreads) {
        fs.writeFileSync(path.join(convDir, `${cid}.db`), 'live-conv-marker');
      }

      // Wait >5.5s so live FakeAgyHub 4% overrides the freshly fetched 100% CloudCode vault snapshot
      await new Promise((r) => setTimeout(r, 5_600));
      await wb.startFakeHub({
        activeEmail: firstAcc.email,
        gemini5hFraction: 0.04,
        claude5hFraction: 0.04,
        runningCascades: activeThreads,
        expectedResumeCascades: activeThreads,
      });

      // Sync live FakeAgyHub 4% locally (without re-polling CloudCode 100%) and enable Auto-Switch ->
      // `resolveLiveActivePoolPct` sees live 4% <= 10% threshold, exchanges real standby token against
      // oauth2.googleapis.com, and hot-reconnects all 3 active threads!
      await wb.refreshLocalOnly();
      await sidebar.locator('[data-action="toggle-autoswitch"]').click();

      await expect
        .poll(async () => (await sidebar.locator('.hero-card .hero-email').textContent())?.trim(), {
          timeout: 25_000,
        })
        .not.toBe(firstAcc.email);

      await expect
        .poll(() => wb.readHubControl().bootGeneration, { timeout: 15_000 })
        .toBe(2);

      const afterHub = wb.readHubControl();
      expect(afterHub.getAuthStatusCalls).toBe(0);
      expect(afterHub.resumedFromRunningProto).toBe(true);
      expect(afterHub.bootProtoRunningIds).toEqual([...activeThreads].sort());
      expect(afterHub.runningCascades).toEqual(activeThreads);
      expect(afterHub.activeEmail).not.toBe(firstAcc.email);
      if (accounts.length === 2) {
        expect(afterHub.activeEmail).toBe(secondAcc.email);
      }
      expect(wb.app.process().pid).toBe(electronPidBefore);

      await wb.saveEvidenceScreenshot('06-live-google-multithread-autoswitch');
    },
  );
});
