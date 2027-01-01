import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect, type WorkbenchTestController } from '../fixtures/vscode-harness';

function seedPair() {
  const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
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
  ];
}

function seedConversationMarkers(wb: WorkbenchTestController, cascadeIds: readonly string[]): void {
  const convDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
  fs.mkdirSync(convDir, { recursive: true });
  for (const cid of cascadeIds) {
    fs.writeFileSync(path.join(convDir, `${cid}.db`), `conv-marker-${cid}`);
  }
}

e2e.describe('07 — Multi-Thread (3 Concurrent Cascades) & Multi-Window / Multi-Project Staggered Hot-Reconnect', () => {
  e2e(
    'M3: preserves and auto-resumes all 3 concurrent running threads inside one workspace across manual & auto switch',
    async ({ wb, sidebar }) => {
      const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
      const electronPidBefore = wb.app.process().pid;
      const threeCascades = ['thread-ui-01', 'thread-api-02', 'thread-db-03'];

      await wb.seedAccounts(seedPair(), alpha.email);
      seedConversationMarkers(wb, threeCascades);

      await wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: threeCascades,
        expectedResumeCascades: threeCascades,
      });
      await wb.executeCommand('antigravitySwitcher.refreshAll');

      await sidebar
        .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

      await expect
        .poll(() => wb.readHubControl().bootGeneration, { timeout: 12_000 })
        .toBe(2);

      const afterHub = wb.readHubControl();
      expect(afterHub.getAuthStatusCalls).toBe(0);
      expect(afterHub.resumedFromRunningProto).toBe(true);
      expect(afterHub.bootProtoRunningIds).toEqual([...threeCascades].sort());
      expect(afterHub.runningCascades).toEqual(threeCascades);
      expect(afterHub.streamedChunks).toContain(`resumed-cascades:${threeCascades.join(',')}`);
      expect(wb.app.process().pid).toBe(electronPidBefore);
    },
  );

  e2e(
    'M4/M6 (Active Initiator + Idle Peer): switching in Project A (running thread) hot-reconnects only Project A while Project B (idle) switches in-place with 0 kills',
    async ({ wb, sidebar }) => {
      const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
      await wb.seedAccounts(seedPair(), alpha.email);
      seedConversationMarkers(wb, ['projA-stream-01']);

      // Boot 2nd real Electron IDE window on Project B sharing the exact same sandbox
      const peerB = await wb.spawnPeerWorkbench({
        slot: 'win-proj-b',
        workspaceName: 'project-beta-idle',
      });
      const sidebarB = await peerB.getSidebarFrame();
      await peerB.wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebarB.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      // Project A has 1 active thread (Case 1); Project B has 0 active threads (Case 2)
      await wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: ['projA-stream-01'],
        expectedResumeCascades: ['projA-stream-01'],
      });
      await peerB.wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: [],
      });

      const peerBHubPidBefore = peerB.wb.readCompanionDiagnostics().hubPid;
      expect(peerBHubPidBefore).toBeGreaterThan(0);

      await wb.refreshLocalOnly();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      // Click [⇄] in Active Project A
      await sidebar
        .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

      // Project A (Case 1) recycled child hub and resumed projA-stream-01
      await expect
        .poll(() => wb.readHubControl().bootGeneration, { timeout: 12_000 })
        .toBe(2);
      const hubA = wb.readHubControl();
      expect(hubA.getAuthStatusCalls).toBe(0);
      expect(hubA.resumedFromRunningProto).toBe(true);
      expect(hubA.runningCascades).toEqual(['projA-stream-01']);
      expect(hubA.activeEmail).toBe(beta.email);

      // Project B (Case 2 Idle) adopted Beta via GetAuthStatus with 0 hub kills and 0 reconnects!
      const hubB = peerB.wb.readHubControl();
      const diagB = peerB.wb.readCompanionDiagnostics();
      expect(hubB.activeEmail).toBe(beta.email);
      expect(hubB.getAuthStatusCalls ?? 0).toBeGreaterThanOrEqual(1);
      expect(hubB.bootGeneration).toBe(1);
      expect(diagB.hubPid).toBe(peerBHubPidBefore);
      expect(diagB.reconnectCount).toBe(0);
    },
  );

  e2e(
    'M4/M6 Reverse (Idle Initiator + Active Peer): switching in Idle Project A switches A in-place while Peer Project B (2 threads) hot-reconnects via .reconnect-peers.json',
    async ({ wb, sidebar }) => {
      const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
      const peerThreads = ['projB-agent-01', 'projB-agent-02'];
      await wb.seedAccounts(seedPair(), alpha.email);
      seedConversationMarkers(wb, peerThreads);

      const peerB = await wb.spawnPeerWorkbench({
        slot: 'win-proj-b-active',
        workspaceName: 'project-beta-streaming',
      });
      const sidebarB = await peerB.getSidebarFrame();
      await peerB.wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebarB.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      // Initiator Project A is Idle (Case 2); Peer Project B is actively running 2 threads (Case 1)
      await wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: [],
      });
      await peerB.wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: peerThreads,
        expectedResumeCascades: peerThreads,
      });

      const initHubPidBefore = wb.readCompanionDiagnostics().hubPid;

      await wb.refreshLocalOnly();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      // Click [⇄] in Idle Initiator Project A
      await sidebar
        .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

      // Initiator Project A stayed on bootGeneration 1 (0 kills, 0 reconnects!)
      expect(wb.readHubControl().bootGeneration).toBe(1);
      expect(wb.readCompanionDiagnostics().hubPid).toBe(initHubPidBefore);
      expect(wb.readCompanionDiagnostics().reconnectCount).toBe(0);

      // Peer Project B received .reconnect-peers.json, called antigravity.reconnect, and resumed both threads!
      await expect
        .poll(() => peerB.wb.readHubControl().bootGeneration, { timeout: 12_000 })
        .toBe(2);
      const hubB = peerB.wb.readHubControl();
      expect(peerB.wb.readCompanionDiagnostics().reconnectCount).toBeGreaterThanOrEqual(1);
      expect(hubB.getAuthStatusCalls).toBe(0);
      expect(hubB.resumedFromRunningProto).toBe(true);
      expect(hubB.bootProtoRunningIds).toEqual([...peerThreads].sort());
      expect(hubB.runningCascades).toEqual(peerThreads);
      expect(hubB.activeEmail).toBe(beta.email);
    },
  );

  e2e(
    'M5/M7 (Both Project Windows Streaming Simultaneously): Auto-Switch staggers RUNNING checkpoints per window so neither window hijacks the other project threads',
    async ({ wb, sidebar }) => {
      const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
      const pidA = wb.app.process().pid;
      const threadsA = ['projA-cascade-1', 'projA-cascade-2'];
      const threadsB = ['projB-cascade-3'];

      await wb.seedAccounts(seedPair(), alpha.email);
      seedConversationMarkers(wb, [...threadsA, ...threadsB]);

      const peerB = await wb.spawnPeerWorkbench({
        slot: 'win-proj-b-dual',
        workspaceName: 'project-beta-dual-active',
      });
      const pidB = peerB.wb.app.process().pid;
      const sidebarB = await peerB.getSidebarFrame();

      // Active quota drops to 4% while BOTH Project A (2 threads) and Project B (1 thread) are streaming!
      wb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.04 });
      await wb.startFakeHub({
        activeEmail: alpha.email,
        gemini5hFraction: 0.04,
        runningCascades: threadsA,
        expectedResumeCascades: threadsA,
      });
      await peerB.wb.startFakeHub({
        activeEmail: alpha.email,
        gemini5hFraction: 0.04,
        runningCascades: threadsB,
        expectedResumeCascades: threadsB,
      });

      await wb.executeCommand('antigravitySwitcher.refreshAll');
      await peerB.wb.executeCommand('antigravitySwitcher.refreshAll');

      // Enable Auto-Switch in Project A -> triggers immediate staggered multi-window failover
      await sidebar.locator('[data-action="toggle-autoswitch"]').click();

      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
        timeout: 18_000,
      });
      await expect
        .poll(() => wb.readHubControl().bootGeneration, { timeout: 15_000 })
        .toBe(2);
      await expect
        .poll(() => peerB.wb.readHubControl().bootGeneration, { timeout: 15_000 })
        .toBe(2);
      await expect(sidebarB.locator('.hero-card .hero-email')).toHaveText(beta.email, {
        timeout: 15_000,
      });

      const hubA = wb.readHubControl();
      const hubB = peerB.wb.readHubControl();

      // Mathematical Anti-Hijack Proof:
      // 1. When Project A booted Gen 2, ONLY Project A's threads were marked RUNNING (Project B's was demoted to IDLE!)
      expect(hubA.bootProtoRunningIds).toEqual([...threadsA].sort());
      expect(hubA.bootProtoRunningIds).not.toContain('projB-cascade-3');
      expect(hubA.resumedFromRunningProto).toBe(true);
      expect(hubA.runningCascades).toEqual(threadsA);

      // 2. When Project B booted Gen 2 via .reconnect-peers.json, ONLY Project B's thread was marked RUNNING!
      expect(hubB.bootProtoRunningIds).toEqual(threadsB);
      expect(hubB.bootProtoRunningIds).not.toContain('projA-cascade-1');
      expect(hubB.resumedFromRunningProto).toBe(true);
      expect(hubB.runningCascades).toEqual(threadsB);

      // 3. Zero GetAuthStatus calls on active hubs and zero window closes on either IDE process!
      expect(hubA.getAuthStatusCalls).toBe(0);
      expect(hubB.getAuthStatusCalls).toBe(0);
      expect(wb.app.process().pid).toBe(pidA);
      expect(peerB.wb.app.process().pid).toBe(pidB);

      await wb.saveEvidenceScreenshot('07-multi-window-staggered-hot-reconnect');
    },
  );

  e2e(
    'M5 3-Project Matrix: 3 open IDE windows (Project A: 2 threads, Project B: 1 thread, Project C: Idle) rotate cleanly in a single switch',
    async ({ wb, sidebar }) => {
      const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
      const threadsA = ['tri-projA-1', 'tri-projA-2'];
      const threadsB = ['tri-projB-1'];

      await wb.seedAccounts(seedPair(), alpha.email);
      seedConversationMarkers(wb, [...threadsA, ...threadsB]);

      const peerB = await wb.spawnPeerWorkbench({
        slot: 'win-tri-b',
        workspaceName: 'project-tri-beta-active',
      });
      const peerC = await wb.spawnPeerWorkbench({
        slot: 'win-tri-c',
        workspaceName: 'project-tri-gamma-idle',
      });
      const sidebarB = await peerB.getSidebarFrame();
      const sidebarC = await peerC.getSidebarFrame();
      await peerB.wb.executeCommand('antigravitySwitcher.refreshAll');
      await peerC.wb.executeCommand('antigravitySwitcher.refreshAll');
      await expect(sidebarB.locator('.hero-card .hero-email')).toHaveText(alpha.email);
      await expect(sidebarC.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      await wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: threadsA,
        expectedResumeCascades: threadsA,
      });
      await peerB.wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: threadsB,
        expectedResumeCascades: threadsB,
      });
      await peerC.wb.startFakeHub({
        activeEmail: alpha.email,
        runningCascades: [],
      });

      const idlePidC = peerC.wb.readCompanionDiagnostics().hubPid;

      await wb.refreshLocalOnly();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

      await sidebar
        .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
        .click();
      await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
        timeout: 20_000,
      });

      await expect
        .poll(() => wb.readHubControl().bootGeneration, { timeout: 15_000 })
        .toBe(2);
      await expect
        .poll(() => peerB.wb.readHubControl().bootGeneration, { timeout: 15_000 })
        .toBe(2);

      // Idle Project C switched in-place (0 kills, 0 reconnects)
      expect(peerC.wb.readHubControl().activeEmail).toBe(beta.email);
      expect(peerC.wb.readHubControl().bootGeneration).toBe(1);
      expect(peerC.wb.readCompanionDiagnostics().hubPid).toBe(idlePidC);
      expect(peerC.wb.readCompanionDiagnostics().reconnectCount).toBe(0);

      // Active Projects A & B both resumed strictly their own threads without cross-window hijacking
      expect(wb.readHubControl().bootProtoRunningIds).toEqual([...threadsA].sort());
      expect(peerB.wb.readHubControl().bootProtoRunningIds).toEqual(threadsB);
    },
  );
});
