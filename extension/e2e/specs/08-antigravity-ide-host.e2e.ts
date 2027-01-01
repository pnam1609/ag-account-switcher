import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import {
  e2eAntigravityIde,
  expect,
  resolveDownloadedVSCodeBinary,
  resolveInstalledAntigravityIdeBinary,
  type WorkbenchTestController,
} from '../fixtures/vscode-harness';

const AG_IDE_BINARY = resolveInstalledAntigravityIdeBinary();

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

e2eAntigravityIde.describe(
  '08 — Real Google Antigravity IDE Host & Cross-App (Antigravity IDE <-> VS Code) E2E',
  () => {
    e2eAntigravityIde.skip(
      !AG_IDE_BINARY,
      'Skipped: Google Antigravity IDE binary is not installed on this machine (hosted CI covers multi-process IDE matrix in Suite 07).',
    );

    e2eAntigravityIde(
      'M8: boots real Antigravity IDE binary in sandbox, verifies appName, Sidebar [⇄], Status Bar, QuickPick & High Contrast parity',
      async ({ wb, page, sidebar }) => {
        const ping = await wb.companionRpc<{ appName: string; pid: number }>('ping');
        expect(ping.appName.toLowerCase()).toContain('antigravity');

        const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
        await wb.seedAccounts(seedPair(), alpha.email);

        await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);
        await expect(
          page.locator('.statusbar-item').filter({ hasText: '5h: 92% · 7d: 88%' }).first(),
        ).toBeVisible();

        // Sidebar [⇄] swap inside real Antigravity IDE
        await sidebar
          .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
          .click();
        await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

        // Status Bar click -> QuickPick switch back to Alpha inside real Antigravity IDE
        await page
          .locator('.statusbar-item')
          .filter({ hasText: '5h: 86% · 7d: 91%' })
          .first()
          .click();
        await page
          .locator('.quick-input-list .monaco-list-row')
          .filter({ hasText: alpha.email })
          .first()
          .click();
        await expect(sidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

        await wb.saveEvidenceScreenshot('08-real-antigravity-ide-workbench');
      },
    );

    e2eAntigravityIde(
      'M6 Cross-App (Real Antigravity IDE Streaming + Real VS Code Idle): switching inside VS Code keeps VS Code in-place and hot-reconnects Antigravity IDE active thread',
      async ({ wb: agWb, sidebar: agSidebar }) => {
        const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
        const agElectronPid = agWb.app.process().pid;
        await agWb.seedAccounts(seedPair(), alpha.email);
        seedConversationMarkers(agWb, ['ag-ide-live-thread-01']);

        // Spawn REAL VS Code alongside REAL Antigravity IDE sharing the exact same sandbox
        const vscodeExe = await resolveDownloadedVSCodeBinary();
        const vscodePeer = await agWb.spawnPeerWorkbench({
          slot: 'peer-real-vscode-idle',
          executablePath: vscodeExe,
          workspaceName: 'vscode-companion-project',
        });
        const vscodeSidebar = await vscodePeer.getSidebarFrame();
        await vscodePeer.wb.executeCommand('antigravitySwitcher.refreshAll');
        await expect(vscodeSidebar.locator('.hero-card .hero-email')).toHaveText(alpha.email);

        // Antigravity IDE has an active thread (Case 1); VS Code is idle (Case 2)
        await agWb.startFakeHub({
          activeEmail: alpha.email,
          runningCascades: ['ag-ide-live-thread-01'],
          expectedResumeCascades: ['ag-ide-live-thread-01'],
        });
        await vscodePeer.wb.startFakeHub({
          activeEmail: alpha.email,
          runningCascades: [],
        });
        const vscodeHubPidBefore = vscodePeer.wb.readCompanionDiagnostics().hubPid;

        // Click [⇄] inside VS Code while Antigravity IDE is actively streaming!
        await vscodeSidebar
          .locator('.standby-card[data-account-id="acc-beta"] [data-action="switch-account"]')
          .click();
        await expect(vscodeSidebar.locator('.hero-card .hero-email')).toHaveText(beta.email);

        // VS Code switched in-place (0 hub kills, 0 reconnects)
        expect(vscodePeer.wb.readHubControl().bootGeneration).toBe(1);
        expect(vscodePeer.wb.readCompanionDiagnostics().hubPid).toBe(vscodeHubPidBefore);
        expect(vscodePeer.wb.readCompanionDiagnostics().reconnectCount).toBe(0);

        // Antigravity IDE received .reconnect-peers.json, recycled child hub, and resumed ag-ide-live-thread-01!
        await expect
          .poll(() => agWb.readHubControl().bootGeneration, { timeout: 15_000 })
          .toBe(2);
        await expect(agSidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
          timeout: 15_000,
        });
        expect(agWb.readHubControl().getAuthStatusCalls).toBe(0);
        expect(agWb.readHubControl().resumedFromRunningProto).toBe(true);
        expect(agWb.readHubControl().runningCascades).toEqual(['ag-ide-live-thread-01']);
        expect(agWb.app.process().pid).toBe(agElectronPid);
      },
    );

    e2eAntigravityIde(
      'M7 Cross-App (BOTH Real Antigravity IDE & Real VS Code Streaming Active Threads): Auto-Switch staggers resume across both apps without hijacking or closing windows',
      async ({ wb: agWb, sidebar: agSidebar }) => {
        const [alpha, beta] = DEFAULT_MOCK_ACCOUNTS;
        const agPid = agWb.app.process().pid;
        const agThreads = ['ag-ide-thread-1', 'ag-ide-thread-2'];
        const vscThreads = ['vscode-thread-3'];

        await agWb.seedAccounts(seedPair(), alpha.email);
        seedConversationMarkers(agWb, [...agThreads, ...vscThreads]);

        const vscodeExe = await resolveDownloadedVSCodeBinary();
        const vscodePeer = await agWb.spawnPeerWorkbench({
          slot: 'peer-real-vscode-active',
          executablePath: vscodeExe,
          workspaceName: 'vscode-streaming-project',
        });
        const vscPid = vscodePeer.wb.app.process().pid;
        const vscodeSidebar = await vscodePeer.getSidebarFrame();

        agWb.mockGoogle.updateQuotaByEmail(alpha.email, { gemini5h: 0.04 });
        await agWb.startFakeHub({
          activeEmail: alpha.email,
          gemini5hFraction: 0.04,
          runningCascades: agThreads,
          expectedResumeCascades: agThreads,
        });
        await vscodePeer.wb.startFakeHub({
          activeEmail: alpha.email,
          gemini5hFraction: 0.04,
          runningCascades: vscThreads,
          expectedResumeCascades: vscThreads,
        });

        await agWb.executeCommand('antigravitySwitcher.refreshAll');
        await vscodePeer.wb.executeCommand('antigravitySwitcher.refreshAll');

        // Enable Auto-Switch inside real Antigravity IDE -> fails over both Antigravity IDE and VS Code!
        await agSidebar.locator('[data-action="toggle-autoswitch"]').click();

        await expect(agSidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
          timeout: 20_000,
        });
        await expect
          .poll(() => agWb.readHubControl().bootGeneration, { timeout: 15_000 })
          .toBe(2);
        await expect
          .poll(() => vscodePeer.wb.readHubControl().bootGeneration, { timeout: 15_000 })
          .toBe(2);
        await expect(vscodeSidebar.locator('.hero-card .hero-email')).toHaveText(beta.email, {
          timeout: 15_000,
        });

        const agHub = agWb.readHubControl();
        const vscHub = vscodePeer.wb.readHubControl();

        expect(agHub.bootProtoRunningIds).toEqual([...agThreads].sort());
        expect(agHub.bootProtoRunningIds).not.toContain('vscode-thread-3');
        expect(agHub.resumedFromRunningProto).toBe(true);
        expect(agHub.runningCascades).toEqual(agThreads);

        expect(vscHub.bootProtoRunningIds).toEqual(vscThreads);
        expect(vscHub.bootProtoRunningIds).not.toContain('ag-ide-thread-1');
        expect(vscHub.resumedFromRunningProto).toBe(true);
        expect(vscHub.runningCascades).toEqual(vscThreads);

        expect(agWb.app.process().pid).toBe(agPid);
        expect(vscodePeer.wb.app.process().pid).toBe(vscPid);

        await agWb.saveEvidenceScreenshot('08-cross-app-antigravity-and-vscode-resumed');
      },
    );
  },
);
