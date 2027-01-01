import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

e2e.describe('11 — Zero-Interrupt AG App (DesktopApp Exit-42) & agy CLI Shared Server Auto-Resume', () => {
  e2e('AG App (HubHostKind::DesktopApp): switches idle in-place (0 kills), hot-restarts active thread with exit-42 + proto resume, skips DesktopClientAdapter double-kill & excludes Desktop from .reconnect-peers.json', async ({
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

    // Seed sentinel running Desktop `state.vscdb` (must NEVER be mutated while AG App is open!)
    const desktopDbDir = path.join(wb.sandboxRoot, 'appdata', 'Antigravity', 'User', 'globalStorage');
    fs.mkdirSync(desktopDbDir, { recursive: true });
    const desktopDbPath = path.join(desktopDbDir, 'state.vscdb');
    const liveSentinel = Buffer.from('LIVE_AG_APP_DESKTOP_SQLITE_MUST_STAY_UNTOUCHED');
    fs.writeFileSync(desktopDbPath, liveSentinel);
    wb.writeRuntimeState({ classic_running: true, classic_ls_pids: [77777] });

    // --- Part A: Case 2 (Idle AG App) -> GetAuthStatus in-place, 0 kills, 0 DesktopClientAdapter double-kill ---
    await wb.startFakeDesktopApp({
      activeEmail: alpha.email,
      runningCascades: [],
    });
    const idleDesktopPid = wb.readDesktopAppControl().currentPid;
    expect(idleDesktopPid).toBeGreaterThan(0);

    await wb.executeCommand('notifications.clearAll').catch(() => undefined);
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    await expect.poll(() => wb.readDesktopAppControl().activeEmail).toBe(beta.email);
    const afterIdleDesktop = wb.readDesktopAppControl();
    expect(afterIdleDesktop.currentPid).toBe(idleDesktopPid);
    expect(afterIdleDesktop.bootGeneration).toBe(1);
    expect(afterIdleDesktop.getAuthStatusCalls).toBeGreaterThanOrEqual(1);
    expect(afterIdleDesktop.exitHistory ?? []).toEqual([]);
    expect(Buffer.compare(fs.readFileSync(desktopDbPath), liveSentinel)).toBe(0);

    // --- Part B: Case 1 (Active-Thread AG App) -> Exit code 42 on Win32, staggered proto resume, 0 GetAuthStatus, 0 IDE peer signals ---
    const agConvDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
    fs.mkdirSync(agConvDir, { recursive: true });
    fs.writeFileSync(path.join(agConvDir, 'desktop-live-01.db'), '');

    await wb.startFakeDesktopApp({
      activeEmail: beta.email,
      runningCascades: ['desktop-live-01'],
      expectedResumeCascades: ['desktop-live-01'],
    });
    const activeDesktopPid = wb.readDesktopAppControl().currentPid;
    const peersFile = path.join(wb.sandboxRoot, 'vault', '.reconnect-peers.json');
    fs.rmSync(peersFile, { force: true });

    await sidebar
      .locator('.standby-card[data-account-id="acc-alpha"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    await expect
      .poll(() => wb.readDesktopAppControl().bootGeneration, { timeout: 12_000 })
      .toBe(2);
    await expect
      .poll(() => wb.readDesktopAppControl().resumedFromRunningProto, { timeout: 10_000 })
      .toBe(true);

    const afterActiveDesktop = wb.readDesktopAppControl();
    expect(afterActiveDesktop.currentPid).not.toBe(activeDesktopPid);
    expect(afterActiveDesktop.activeEmail).toBe(alpha.email);
    expect(afterActiveDesktop.getAuthStatusCalls).toBe(0);
    expect(afterActiveDesktop.bootProtoRunningIds).toEqual(['desktop-live-01']);
    expect(afterActiveDesktop.streamedChunks).toEqual(
      expect.arrayContaining([`resumed-gen2-as-${alpha.email}`]),
    );
    expect((afterActiveDesktop.exitHistory ?? []).length).toBeGreaterThanOrEqual(1);
    if (process.platform === 'win32') {
      expect(afterActiveDesktop.exitHistory![0].exitCode).toBe(42);
      expect(afterActiveDesktop.exitHistory![0].exitSignal).toBeNull();
    } else {
      expect(afterActiveDesktop.exitHistory![0].exitSignal).toBe('SIGKILL');
    }

    // DesktopApp MUST be excluded from IDE `.reconnect-peers.json` and trigger 0 IDE reconnects
    expect(fs.existsSync(peersFile)).toBe(false);
    expect(wb.readCompanionDiagnostics().reconnectCount).toBe(0);
    expect(Buffer.compare(fs.readFileSync(desktopDbPath), liveSentinel)).toBe(0);
    await expect(page.locator('.monaco-workbench')).toBeVisible();
  });

  e2e('agy CLI Shared Server (cli-server.json): Case 2 idle in-place, Case 2->1 promotion, Case 1 active jetbox_summaries_proto.pb respawn, Hover SVG agy badge & missing-binary fail-safe', async ({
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

    // --- Part A: Case 2 (Idle CLI Shared Server) -> GetAuthStatus in-place (0 restarts) + Hover SVG shows `agy` ---
    await wb.startFakeCliServer({
      activeEmail: alpha.email,
      runningCascades: [],
    });
    const idleCliPid = wb.readCliServerControl().currentPid;
    expect(idleCliPid).toBeGreaterThan(0);

    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    await expect.poll(() => wb.readCliServerControl().activeEmail).toBe(beta.email);
    const afterIdleCli = wb.readCliServerControl();
    expect(afterIdleCli.currentPid).toBe(idleCliPid);
    expect(afterIdleCli.bootGeneration).toBe(1);
    expect(afterIdleCli.getAuthStatusCalls).toBeGreaterThanOrEqual(1);

    // Status Bar Hover SVG must reflect running `agy` CLI client (`is_any_agy_cli_running() === true`)
    const statusBar = page.locator('.statusbar-item').filter({ hasText: '5h: 86%' }).first();
    await expect(statusBar).toBeVisible();
    const hoverSvg = await wb.readStatusBarHoverSvg(statusBar);
    expect(hoverSvg.svg).toContain('agy');

    // --- Part B: Case 2 -> Case 1 Promotion (idle CLI server refuses email adoption) ---
    wb.updateCliServerControl({ refuseEmailAdoption: true });
    await sidebar
      .locator('.standby-card[data-account-id="acc-alpha"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    await expect
      .poll(() => wb.readCliServerControl().bootGeneration, { timeout: 12_000 })
      .toBe(2);
    const afterPromoCli = wb.readCliServerControl();
    expect(afterPromoCli.currentPid).not.toBe(idleCliPid);
    expect(afterPromoCli.activeEmail).toBe(alpha.email);
    expect(afterPromoCli.respawnCommandCalls).toBe(1);

    // --- Part C: Case 1 (Active CLI Turn) -> 0 GetAuthStatus, jetbox_summaries_proto.pb checkpoint + agy server start respawn ---
    const cliConvDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity-cli', 'conversations');
    fs.mkdirSync(cliConvDir, { recursive: true });
    fs.writeFileSync(path.join(cliConvDir, 'cli-active-01.db'), '');

    await wb.startFakeCliServer({
      activeEmail: alpha.email,
      runningCascades: ['cli-active-01'],
      expectedResumeCascades: ['cli-active-01'],
    });
    const activeCliPid = wb.readCliServerControl().currentPid;

    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    await expect
      .poll(() => wb.readCliServerControl().bootGeneration, { timeout: 12_000 })
      .toBe(2);
    await expect
      .poll(() => wb.readCliServerControl().resumedFromRunningProto, { timeout: 10_000 })
      .toBe(true);

    const afterActiveCli = wb.readCliServerControl();
    expect(afterActiveCli.currentPid).not.toBe(activeCliPid);
    expect(afterActiveCli.activeEmail).toBe(beta.email);
    expect(afterActiveCli.getAuthStatusCalls).toBe(0);
    expect(afterActiveCli.bootProtoRunningIds).toEqual(['cli-active-01']);
    expect(afterActiveCli.streamedChunks).toEqual(
      expect.arrayContaining([`resumed-gen2-as-${beta.email}`]),
    );
    expect(
      fs.existsSync(
        path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity-cli', 'jetbox_summaries_proto.pb'),
      ),
    ).toBe(true);

    // --- Part D: Fail-Safe Missing `exePath` on Active Case 1 -> never kills live CLI daemon & never leaks host `agy` ---
    fs.writeFileSync(path.join(cliConvDir, 'cli-active-02.db'), '');
    await wb.startFakeCliServer({
      activeEmail: beta.email,
      runningCascades: ['cli-active-02'],
      omitExePath: true,
    });
    const strandedGuardPid = wb.readCliServerControl().currentPid!;

    await sidebar
      .locator('.standby-card[data-account-id="acc-alpha"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

    // Process MUST remain alive (credentials_only fallback; zero respawn attempts; never escapes sandbox!)
    expect(wb.readCliServerControl().bootGeneration).toBe(1);
    expect(wb.readCliServerControl().currentPid).toBe(strandedGuardPid);
    expect(() => process.kill(strandedGuardPid, 0)).not.toThrow();
  });

  e2e('switchAccountTarget 4/4 target-filter isolation: IdeOnly, DesktopOnly, and agy CLI only touch strictly their requested client', async ({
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

    const agConvDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
    fs.mkdirSync(agConvDir, { recursive: true });
    fs.writeFileSync(path.join(agConvDir, 'app-only-cid.db'), '');

    const startAllThree = async (email: string) => {
      await wb.startFakeHub({ activeEmail: email, runningCascades: [] });
      await wb.startFakeDesktopApp({
        activeEmail: email,
        runningCascades: ['app-only-cid'],
        expectedResumeCascades: ['app-only-cid'],
      });
      await wb.startFakeCliServer({ activeEmail: email, runningCascades: [] });
    };

    const pickTargetForBeta = async (label: string) => {
      const cmd = wb.executeCommand('antigravitySwitcher.switchAccountTarget', {
        accountId: 'acc-beta',
      });
      const row = page
        .locator('.quick-input-list .monaco-list-row')
        .filter({ hasText: label })
        .first();
      await expect(row).toBeVisible();
      await row.click();
      await cmd;
    };

    // 1. `Antigravity IDE / VS Code Hub only` (`ide`): ONLY VS Code hub adopts Beta; AG App & CLI stay on Alpha
    await startAllThree(alpha.email);
    await pickTargetForBeta('Antigravity IDE / VS Code Hub only');
    await expect.poll(() => wb.readHubControl().activeEmail).toBe(beta.email);
    expect(wb.readHubControl().getAuthStatusCalls).toBeGreaterThanOrEqual(1);
    expect(wb.readDesktopAppControl().activeEmail).toBe(alpha.email);
    expect(wb.readDesktopAppControl().bootGeneration).toBe(1);
    expect(wb.readCliServerControl().activeEmail).toBe(alpha.email);
    expect(wb.readCliServerControl().getAuthStatusCalls).toBe(0);

    // 2. `Antigravity Desktop App only` (`classic`): ONLY AG App recycles with exit-42 & resumes; IDE & CLI & WSL untouched!
    fs.rmSync(path.join(wb.sandboxRoot, 'wsl-home'), { recursive: true, force: true });
    await startAllThree(alpha.email);
    await pickTargetForBeta('Antigravity Desktop App only');
    await expect
      .poll(() => wb.readDesktopAppControl().bootGeneration, { timeout: 12_000 })
      .toBe(2);
    expect(wb.readDesktopAppControl().activeEmail).toBe(beta.email);
    expect(wb.readDesktopAppControl().bootProtoRunningIds).toEqual(['app-only-cid']);
    expect(wb.readHubControl().activeEmail).toBe(alpha.email);
    expect(wb.readHubControl().getAuthStatusCalls).toBe(0);
    expect(wb.readCliServerControl().activeEmail).toBe(alpha.email);
    expect(wb.readCliServerControl().getAuthStatusCalls).toBe(0);
    expect(fs.existsSync(path.join(wb.sandboxRoot, 'wsl-home'))).toBe(false);

    // 3. `agy CLI only` (`agy`): ONLY CLI server + WSL sync to Beta (incl. WSL settings.json); IDE & AG App stay untouched!
    await startAllThree(alpha.email);
    await pickTargetForBeta('agy CLI only');
    await expect.poll(() => wb.readCliServerControl().activeEmail).toBe(beta.email);
    expect(wb.readCliServerControl().getAuthStatusCalls).toBeGreaterThanOrEqual(1);
    expect(wb.readHubControl().activeEmail).toBe(alpha.email);
    expect(wb.readHubControl().getAuthStatusCalls).toBe(0);
    expect(wb.readDesktopAppControl().activeEmail).toBe(alpha.email);
    expect(wb.readDesktopAppControl().bootGeneration).toBe(1);
    const wslAccounts = JSON.parse(
      fs.readFileSync(
        path.join(wb.sandboxRoot, 'wsl-home', '.gemini', 'google_accounts.json'),
        'utf8',
      ),
    ) as { active?: string };
    expect(wslAccounts.active).toBe(beta.email);
    const wslSettings = JSON.parse(
      fs.readFileSync(
        path.join(wb.sandboxRoot, 'wsl-home', '.gemini', 'antigravity-cli', 'settings.json'),
        'utf8',
      ),
    ) as { sharedServer?: string };
    expect(wslSettings.sharedServer).toBe('auto-start');
    await expect(sidebar.locator('.hero-card')).toBeVisible();
  });

  e2e('Full 4-Client Simultaneous Active-Chat Auto-Switch + Unmanaged --no-server Guard: VS Code Active + Peer Idle + AG App Active + agy CLI Shared Server Active', async ({
    wb,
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
          gemini5h: 0.04,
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

    const agConvDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
    const cliConvDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity-cli', 'conversations');
    fs.mkdirSync(agConvDir, { recursive: true });
    fs.mkdirSync(cliConvDir, { recursive: true });
    fs.writeFileSync(path.join(agConvDir, 'vsc-cid-1.db'), '');
    fs.writeFileSync(path.join(agConvDir, 'app-cid-2.db'), '');
    fs.writeFileSync(path.join(cliConvDir, 'cli-cid-3.db'), '');

    const primaryAppPid = wb.app.process().pid;
    const peerB = await wb.spawnPeerWorkbench({
      slot: 'win-peer-idle',
      workspaceName: 'project-peer-idle',
    });
    const peerAppPid = peerB.wb.app.process().pid;

    await wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.04,
      claude5hFraction: 0.64,
      runningCascades: ['vsc-cid-1'],
      expectedResumeCascades: ['vsc-cid-1'],
    });
    await peerB.wb.startFakeHub({
      activeEmail: alpha.email,
      gemini5hFraction: 0.04,
      runningCascades: [],
    });
    await wb.startFakeDesktopApp({
      activeEmail: alpha.email,
      gemini5hFraction: 0.04,
      runningCascades: ['app-cid-2'],
      expectedResumeCascades: ['app-cid-2'],
    });
    await wb.startFakeCliServer({
      activeEmail: alpha.email,
      runningCascades: ['cli-cid-3'],
      expectedResumeCascades: ['cli-cid-3'],
    });

    const peerIdlePid = peerB.wb.readHubControl().currentPid;
    wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.04 });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    // 1. Unmanaged `--no-server` (`agy_cli_active: true`) MUST still fail closed even when `cli-server.json` is live!
    wb.writeRuntimeState({ agy_cli_active: true });
    await sidebar.locator('[data-action="toggle-autoswitch"]').click();
    await new Promise((r) => setTimeout(r, 800));
    expect(wb.readHubControl().activeEmail).toBe(alpha.email);
    expect(wb.readDesktopAppControl().bootGeneration).toBe(1);
    expect(wb.readCliServerControl().bootGeneration).toBe(1);

    // 2. Unmanaged session exits (`agy_cli_active: false`) while managed `cli-server.json` stays running!
    //    Wait sandbox cooldown (`1.5s` in E2E) -> refresh -> ALL 4 clients switch & resume automatically with 0 hijacks!
    wb.writeRuntimeState({ agy_cli_active: false });
    await new Promise((r) => setTimeout(r, 1_650));
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
      timeout: 20_000,
    });
    await expect.poll(() => wb.readHubControl().bootGeneration, { timeout: 15_000 }).toBe(2);
    await expect
      .poll(() => wb.readDesktopAppControl().bootGeneration, { timeout: 15_000 })
      .toBe(2);
    await expect
      .poll(() => wb.readCliServerControl().bootGeneration, { timeout: 15_000 })
      .toBe(2);
    await expect.poll(() => peerB.wb.readHubControl().activeEmail, { timeout: 12_000 }).toBe(beta.email);

    // Primary VS Code (Case 1): strictly its own `vsc-cid-1`, 0 GetAuthStatus
    const primaryAfter = wb.readHubControl();
    expect(primaryAfter.activeEmail).toBe(beta.email);
    expect(primaryAfter.getAuthStatusCalls).toBe(0);
    expect(primaryAfter.bootProtoRunningIds).toEqual(['vsc-cid-1']);
    expect(primaryAfter.resumedFromRunningProto).toBe(true);

    // Peer VS Code (Case 2 Idle): in-place GetAuthStatus, 0 restarts, 0 reconnects
    const peerAfter = peerB.wb.readHubControl();
    expect(peerAfter.currentPid).toBe(peerIdlePid);
    expect(peerAfter.bootGeneration).toBe(1);
    expect(peerAfter.getAuthStatusCalls).toBeGreaterThanOrEqual(1);
    expect(peerB.wb.readCompanionDiagnostics().reconnectCount).toBe(0);

    // AG App (DesktopApp Case 1): exit-42 on Win32, strictly its own `app-cid-2` (proves pre-kill checkpoint eliminates 0ms race!), 0 GetAuthStatus
    const desktopAfter = wb.readDesktopAppControl();
    expect(desktopAfter.activeEmail).toBe(beta.email);
    expect(desktopAfter.getAuthStatusCalls).toBe(0);
    expect(desktopAfter.bootProtoRunningIds).toEqual(['app-cid-2']);
    expect(desktopAfter.resumedFromRunningProto).toBe(true);
    if (process.platform === 'win32') {
      expect(desktopAfter.exitHistory![0].exitCode).toBe(42);
    }

    // agy CLI Shared Server (Case 1): strictly `cli-cid-3` from jetbox_summaries_proto.pb, 0 GetAuthStatus
    const cliAfter = wb.readCliServerControl();
    expect(cliAfter.activeEmail).toBe(beta.email);
    expect(cliAfter.getAuthStatusCalls).toBe(0);
    expect(cliAfter.bootProtoRunningIds).toEqual(['cli-cid-3']);
    expect(cliAfter.resumedFromRunningProto).toBe(true);

    // Zero IDE window closes across both Electron hosts
    expect(wb.app.process().pid).toBe(primaryAppPid);
    expect(peerB.wb.app.process().pid).toBe(peerAppPid);
    await wb.saveEvidenceScreenshot('11-four-client-zero-interrupt-autoswitch');
  });
});
