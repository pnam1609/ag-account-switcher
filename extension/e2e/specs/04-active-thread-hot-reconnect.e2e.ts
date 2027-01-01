import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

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

e2e.describe('04 — Per-Window Adaptive Hub Switch & Active-Thread Auto-Resume (Zero Window Closes)', () => {
  e2e('Case 2 (Idle Window): switches hub in-place via GetAuthStatus with 0 hub kills and 0 reconnects', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const electronPidBefore = wb.app.process().pid;

    await wb.seedAccounts(seedPair(), alpha.email);
    await wb.startFakeHub({
      activeEmail: alpha.email,
      runningCascades: [],
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    const initialDiag = wb.readCompanionDiagnostics();
    expect(initialDiag.hubPid).toBeGreaterThan(0);

    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    const afterHub = wb.readHubControl();
    const afterDiag = wb.readCompanionDiagnostics();

    expect(afterHub.activeEmail).toBe(beta.email);
    expect(afterHub.getAuthStatusCalls ?? 0).toBeGreaterThanOrEqual(1);
    expect(afterHub.bootGeneration).toBe(1);
    expect(afterDiag.hubPid).toBe(initialDiag.hubPid);
    expect(afterDiag.reconnectCount).toBe(0);
    expect(wb.app.process().pid).toBe(electronPidBefore);
  });

  e2e('Case 1 (Active Streaming Thread): recycles child hub with 0 GetAuthStatus calls, stamps RUNNING proto, and auto-resumes stream', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    const electronPidBefore = wb.app.process().pid;
    const cascadeId = 'cascade-live-streaming-01';

    await wb.seedAccounts(seedPair(), alpha.email);

    // Seed an active conversation file on disk before switch (with no RUNNING proto yet)
    const convDir = path.join(wb.sandboxRoot, 'home', '.gemini', 'antigravity', 'conversations');
    const pbPath = path.join(
      wb.sandboxRoot,
      'home',
      '.gemini',
      '.antigravity_unused', // sanity check: real path is antigravity/agyhub_summaries_proto.pb
    );
    void pbPath;
    fs.mkdirSync(convDir, { recursive: true });
    fs.writeFileSync(path.join(convDir, `${cascadeId}.db`), 'placeholder-conv-mtime-marker');

    const realPbPath = path.join(
      wb.sandboxRoot,
      'home',
      '.gemini',
      'antigravity',
      'agyhub_summaries_proto.pb',
    );
    expect(fs.existsSync(realPbPath)).toBe(false);

    await wb.startFakeHub({
      activeEmail: alpha.email,
      runningCascades: [cascadeId],
      expectedResumeCascades: [cascadeId],
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    const hubPidBefore = wb.readCompanionDiagnostics().hubPid;
    expect(hubPidBefore).toBeGreaterThan(0);

    // Switch while cascade-live-streaming-01 is actively RUNNING!
    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    await expect
      .poll(() => wb.readCompanionDiagnostics().reconnectCount, { timeout: 10_000 })
      .toBeGreaterThanOrEqual(1);
    await expect
      .poll(() => wb.readHubControl().bootGeneration, { timeout: 10_000 })
      .toBe(2);

    const afterHub = wb.readHubControl();
    const afterDiag = wb.readCompanionDiagnostics();

    // Critical Case 1 Invariants:
    // 1. NEVER calls GetAuthStatus on an active-thread hub
    expect(afterHub.getAuthStatusCalls).toBe(0);
    // 2. cascade_resume.rs stamped CASCADE_RUN_STATUS_RUNNING ([0x28, 0x02]) into agyhub_summaries_proto.pb
    expect(fs.existsSync(realPbPath)).toBe(true);
    expect(afterHub.resumedFromRunningProto).toBe(true);
    // 3. New hub generation booted under new PID/port, adopted Beta, and continued streaming the active thread!
    expect(afterHub.activeEmail).toBe(beta.email);
    expect(afterDiag.hubPid).not.toBe(hubPidBefore);
    expect(afterHub.runningCascades).toContain(cascadeId);
    expect(afterHub.streamedChunks).toContain(`resumed-gen2-as-${beta.email}`);
    // 4. Real VS Code Electron window NEVER closed
    expect(wb.app.process().pid).toBe(electronPidBefore);

    await wb.saveEvidenceScreenshot('04-active-thread-hot-reconnect-resumed');
  });

  e2e('promotes unresponsive Case 2 idle hub to Case 1 child-hub recycle when email adoption refuses within 1.5s budget', async ({
    wb,
    sidebar,
  }) => {
    const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(seedPair(), alpha.email);

    await wb.startFakeHub({
      activeEmail: alpha.email,
      runningCascades: [],
      refuseEmailAdoption: true,
    });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await sidebar
      .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
      .click();
    await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

    await expect
      .poll(() => wb.readCompanionDiagnostics().reconnectCount, { timeout: 10_000 })
      .toBeGreaterThanOrEqual(1);
    const afterHub = wb.readHubControl();
    expect(afterHub.bootGeneration).toBe(2);
    expect(afterHub.activeEmail).toBe(beta.email);
  });

  e2e('consumes zero-secret .reconnect-peers.json signal scoped to Extension Host PID and ignores unmatched PIDs', async ({
    wb,
  }) => {
    const ping = await wb.companionRpc<{ pid: number }>('ping');
    expect(ping.pid).toBeGreaterThan(0);

    const signalFile = path.join(wb.sandboxRoot, 'vault', '.reconnect-peers.json');
    const nowUnix = Math.floor(Date.now() / 1000);

    // 1. Signal targeting an unrelated PID -> ignored (`reconnectCount === 0`)
    fs.writeFileSync(
      signalFile,
      JSON.stringify({
        nonce: 'unmatched-pid-nonce-001',
        created_at_unix: nowUnix,
        peer_root_pids: [999_991],
        peer_tree_pids: [999_991, 999_992],
      }),
      'utf8',
    );
    await new Promise((r) => setTimeout(r, 1_250));
    expect(wb.readCompanionDiagnostics().reconnectCount).toBe(0);

    // 2. Signal targeting our live Extension Host PID -> triggers antigravity.reconnect within <= 1.5s
    const matchingPayload = {
      nonce: 'matched-peer-window-nonce-002',
      created_at_unix: Math.floor(Date.now() / 1000),
      peer_root_pids: [ping.pid],
      peer_tree_pids: [ping.pid],
    };
    const rawJson = JSON.stringify(matchingPayload);
    expect(rawJson).not.toContain('1//');
    expect(rawJson).not.toContain('ya29.');
    fs.writeFileSync(signalFile, rawJson, 'utf8');

    await expect
      .poll(() => wb.readCompanionDiagnostics().reconnectCount, { timeout: 4_000 })
      .toBe(1);
  });
});
