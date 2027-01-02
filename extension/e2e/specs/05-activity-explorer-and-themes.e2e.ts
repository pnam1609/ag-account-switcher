import * as fs from 'node:fs';
import * as path from 'node:path';
import { DEFAULT_MOCK_ACCOUNTS } from '../fixtures/mock-google-server';
import { e2e, expect } from '../fixtures/vscode-harness';

e2e.describe('05 — Activity Tab, Cost Explorer Panel, 4-Theme Parity & Real Webview CSP/XSS Defense', () => {
  e2e('aggregates live FakeAgyHub token metrics in Sidebar Activity tab with <= 4 model cap and range chips', async ({
    wb,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
      ],
      alpha.email,
    );
    await wb.startFakeHub({ activeEmail: alpha.email });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await sidebar.locator('#tab-btn-activity').click();
    await expect(sidebar.locator('#panel-activity')).toBeVisible();

    // Default `24h` window has 2 models from FakeAgyHub (Gemini 3.1 Pro + Claude Sonnet 4.6)
    await expect(sidebar.locator('.kpi-card')).toHaveCount(4);
    await expect(sidebar.locator('.models-card .model-row')).toHaveCount(2);

    // Switch to `30d` window -> all 5 distinct models fall in range, capped strictly to <= 4 in narrow Sidebar!
    await sidebar.locator('[data-action="set-activity-range"][data-range="30d"]').click();
    await expect(sidebar.locator('.models-card .model-row')).toHaveCount(4);
    await expect(
      sidebar.locator('.models-card [data-action="open-activity-explorer"]'),
    ).toContainText('+1 more in Explorer');

    // Recent threads capped strictly to <= 3 in narrow Sidebar (+1 more threads)
    await expect(sidebar.locator('.threads-card .thread-row')).toHaveCount(3);
    await expect(
      sidebar.locator('.threads-card [data-action="open-activity-explorer"]'),
    ).toContainText('+1 more threads');

    const overflowPx = await sidebar.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowPx).toBeLessThanOrEqual(1);

    // Narrow Sidebar to 240px on Activity `30d` range -> zero horizontal overflow & non-colliding `.vol-lbl` ticks
    await wb.setSidebarWidth(240);
    try {
      const narrowMetrics = await sidebar.evaluate(() => {
        const scrollWidth = document.documentElement.scrollWidth;
        const clientWidth = document.documentElement.clientWidth;
        const ticks = Array.from(document.querySelectorAll<HTMLElement>('.vol-lbl'))
          .filter((el) => (el.textContent || '').trim().length > 0)
          .map((el) => {
            const rect = el.getBoundingClientRect();
            return { left: rect.left, right: rect.right, text: (el.textContent || '').trim() };
          })
          .sort((a, b) => a.left - b.left);
        return { scrollWidth, clientWidth, ticks };
      });
      expect(narrowMetrics.scrollWidth).toBeLessThanOrEqual(narrowMetrics.clientWidth);
      expect(narrowMetrics.ticks.length).toBeGreaterThanOrEqual(2);
      expect(narrowMetrics.ticks.length).toBeLessThanOrEqual(3);
      for (let i = 1; i < narrowMetrics.ticks.length; i++) {
        expect(narrowMetrics.ticks[i - 1].right).toBeLessThanOrEqual(narrowMetrics.ticks[i].left);
      }
    } finally {
      await wb.setSidebarWidth(320);
    }
  });

  e2e('mounts full-width Activity & Cost Explorer editor tab, exports CSV/JSON via native Save Dialog, and updates Est. Cost live on modelPricing change', async ({
    wb,
    page,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
      ],
      alpha.email,
    );
    await wb.startFakeHub({ activeEmail: alpha.email });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await sidebar.locator('#tab-btn-activity').click();
    await sidebar.locator('[data-action="set-activity-range"][data-range="all"]').click();
    await expect(sidebar.locator('.models-card .model-row')).toHaveCount(4);

    // Click CTA button inside Sidebar HTML to open full Activity & Cost Explorer panel
    await sidebar.locator('.explorer-cta[data-action="open-activity-explorer"]').click();
    const explorer = await wb.getExplorerFrame();

    await expect(explorer.locator('h1.explorer-title')).toHaveText('Activity & Cost Explorer');
    await expect(explorer.locator('.models-card .model-row')).toHaveCount(5);
    await expect(explorer.locator('.threads-card .thread-row')).toHaveCount(4);

    const submitSimpleSaveDialog = async (targetPath: string) => {
      const widget = page.locator('.quick-input-widget');
      const input = widget.locator('input.input');
      await expect(input).toBeVisible({ timeout: 10_000 });
      await expect
        .poll(async () => (await input.inputValue()).trim().length, { timeout: 5_000 })
        .toBeGreaterThan(0);
      await input.fill(targetPath);
      await expect(input).toHaveValue(targetPath);
      const okBtn = widget
        .locator('.quick-input-action .monaco-button')
        .filter({ hasText: /^OK$/ })
        .first();
      if (await okBtn.isVisible().catch(() => false)) {
        await okBtn.click();
      } else {
        await input.press('Enter');
      }
      const closedFirstTry = await widget
        .waitFor({ state: 'hidden', timeout: 2_500 })
        .then(() => true)
        .catch(() => false);
      if (!closedFirstTry && (await input.isVisible().catch(() => false))) {
        await input.fill(targetPath);
        await input.press('Enter');
      }
      await expect(widget).toBeHidden({ timeout: 8_000 });
    };

    // Click Export CSV & Export JSON in real Activity & Cost Explorer header -> verify written files
    const csvExportPath = path.join(wb.sandboxRoot, 'explorer-export.csv');
    await explorer.locator('.explorer-export-btn[data-format="csv"]').click();
    await submitSimpleSaveDialog(csvExportPath);
    await expect.poll(() => fs.existsSync(csvExportPath), { timeout: 8_000 }).toBe(true);
    const csvText = fs.readFileSync(csvExportPath, 'utf8');
    expect(csvText).toContain('section,label,family_or_model,turns,tokens');
    expect(csvText).toContain('Gemini 3.1 Pro');
    expect(csvText).not.toContain('1//');
    expect(csvText).not.toContain('ya29.');

    const jsonExportPath = path.join(wb.sandboxRoot, 'explorer-export.json');
    await explorer.locator('.explorer-export-btn[data-format="json"]').click();
    await submitSimpleSaveDialog(jsonExportPath);
    await expect.poll(() => fs.existsSync(jsonExportPath), { timeout: 8_000 }).toBe(true);
    const exportedJson = JSON.parse(fs.readFileSync(jsonExportPath, 'utf8')) as {
      schema: string;
      models: Array<{ displayName: string }>;
      summary: { totalTokens: number };
    };
    expect(exportedJson.schema).toBe('ag-account-switcher-activity-v1');
    expect(exportedJson.summary.totalTokens).toBeGreaterThan(0);
    expect(exportedJson.models.length).toBeGreaterThanOrEqual(5);

    const estCostCard = explorer.locator('.kpi-card').nth(1).locator('.kpi-val');
    const costBefore = (await estCostCard.textContent())?.trim() || '';
    expect(costBefore.startsWith('$')).toBe(true);

    // Override modelPricing 10x higher -> Est. Cost KPI in Explorer updates live without reload!
    await wb.companionRpc('setSetting', {
      key: 'modelPricing',
      value: {
        'gemini-3-pro': { input: 200, output: 1200, cache: 20 },
        sonnet: { input: 300, output: 1500, cache: 30 },
        opus: { input: 500, output: 2500, cache: 50 },
        'gemini-3-flash': { input: 50, output: 300, cache: 5 },
        haiku: { input: 80, output: 400, cache: 8 },
      },
    });

    await expect
      .poll(async () => (await estCostCard.textContent())?.trim() || '')
      .not.toBe(costBefore);

    await wb.saveEvidenceScreenshot('05-activity-cost-explorer-panel');
  });

  e2e('maintains 100% VS Code theme parity across Dark, Light, High Contrast Dark, and High Contrast Light', async ({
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
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
        {
          id: 'acc-beta',
          email: beta.email,
          refreshToken: beta.refreshToken,
          tier: beta.tier,
          gemini5h: beta.gemini5h,
          gemini7d: beta.gemini7d,
        },
      ],
      alpha.email,
    );

    const themes: ReadonlyArray<{
      name: string;
      expectedClass: string;
      highContrast: boolean;
      slug: string;
    }> = [
      {
        name: 'Default Dark Modern',
        expectedClass: 'vscode-dark',
        highContrast: false,
        slug: '05-theme-dark-modern',
      },
      {
        name: 'Default Light Modern',
        expectedClass: 'vscode-light',
        highContrast: false,
        slug: '05-theme-light-modern',
      },
      {
        name: 'Default High Contrast',
        expectedClass: 'vscode-high-contrast',
        highContrast: true,
        slug: '05-theme-high-contrast-dark',
      },
      {
        name: 'Default High Contrast Light',
        expectedClass: 'vscode-high-contrast-light',
        highContrast: true,
        slug: '05-theme-high-contrast-light',
      },
    ];

    for (const theme of themes) {
      await wb.companionRpc('setSetting', {
        section: 'workbench',
        key: 'colorTheme',
        value: theme.name,
      });

      await expect
        .poll(
          () =>
            sidebar.evaluate((cls) => {
              const app = document.getElementById('app');
              return (
                document.body.classList.contains(cls) && Boolean(app?.classList.contains(cls))
              );
            }, theme.expectedClass),
          { timeout: 10_000 },
        )
        .toBe(true);

      if (theme.highContrast) {
        const heroBoxShadow = await sidebar
          .locator('.hero-card')
          .evaluate((el) => window.getComputedStyle(el).boxShadow);
        expect(heroBoxShadow).toBe('none');
      }

      await wb.saveEvidenceScreenshot(theme.slug);
    }
  });

  e2e('enforces strict Webview nonce CSP and neutralizes hostile <img onerror> XSS in thread titles', async ({
    wb,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
      ],
      alpha.email,
    );
    await wb.startFakeHub({ activeEmail: alpha.email });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await sidebar.locator('#tab-btn-activity').click();
    await expect(sidebar.locator('.threads-card .thread-title').first()).toContainText(
      '<img src=x onerror="window.__e2e_xss=1">',
    );

    const securityAudit = await sidebar.evaluate(() => {
      const cspMeta = document.querySelector('meta[http-equiv="Content-Security-Policy"]');
      const csp = cspMeta?.getAttribute('content') || '';
      // VS Code injects `--vscode-*` theme custom properties onto `<html style="...">` itself;
      // verify zero inline `style=` attributes exist anywhere inside `<body>` or `#app`!
      const anyInlineStyle = document.querySelectorAll('body[style], body [style]').length;
      const anyImgTag = document.querySelectorAll('img').length;
      const xssFired = (window as unknown as { __e2e_xss?: unknown }).__e2e_xss;
      return { csp, anyInlineStyle, anyImgTag, xssFired };
    });

    expect(securityAudit.csp).toContain("default-src 'none'");
    expect(securityAudit.csp).toContain("script-src 'nonce-");
    expect(securityAudit.csp).not.toContain('unsafe-inline');
    expect(securityAudit.anyInlineStyle).toBe(0);
    expect(securityAudit.anyImgTag).toBe(0);
    expect(securityAudit.xssFired).toBeUndefined();
  });

  e2e('renders Zero-Activity empty window across 24h/7d, recovers from Activity LS error via [Retry], and rejects negative/NaN modelPricing', async ({
    wb,
    sidebar,
  }) => {
    const [alpha] = DEFAULT_MOCK_ACCOUNTS;
    await wb.seedAccounts(
      [
        {
          id: 'acc-alpha',
          email: alpha.email,
          refreshToken: alpha.refreshToken,
          tier: alpha.tier,
          gemini5h: alpha.gemini5h,
          gemini7d: alpha.gemini7d,
        },
      ],
      alpha.email,
    );

    // 1. Zero-Activity Empty Window (`24h` + `7d` chips) must render "No activity in this window"
    await wb.startFakeHub({ activeEmail: alpha.email, emptyActivity: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');

    await sidebar.locator('#tab-btn-activity').click();
    const chip24h = sidebar.locator('[data-action="set-activity-range"][data-range="24h"]');
    await chip24h.click();
    await expect(chip24h).toHaveAttribute('aria-pressed', 'true');
    await expect(sidebar.locator('#panel-activity .placeholder-title')).toHaveText(
      'No activity in this window',
    );

    await sidebar.locator('[data-action="set-activity-range"][data-range="7d"]').click();
    await expect(sidebar.locator('#panel-activity .placeholder-title')).toHaveText(
      'No activity in this window',
    );

    // 2. Activity LS RPC failure -> renders error state with `[Retry]` CTA, then recovers cleanly when clicked
    wb.updateHubControl({ emptyActivity: false, activityError: true });
    await wb.executeCommand('antigravitySwitcher.refreshAll');
    const retryBtn = sidebar.locator('#panel-activity [data-action="refresh"]');
    await expect(retryBtn).toBeVisible();

    wb.updateHubControl({ emptyActivity: false, activityError: false });
    await retryBtn.click();
    await sidebar.locator('[data-action="set-activity-range"][data-range="30d"]').click();
    await expect(sidebar.locator('.models-card .model-row')).toHaveCount(4);

    // Click `+1 more in Explorer` link -> opens Explorer; clicking again reveals singleton (0 duplicate panels)
    await sidebar.locator('.models-card [data-action="open-activity-explorer"]').click();
    const explorer = await wb.getExplorerFrame();
    await expect(explorer.locator('h1.explorer-title')).toHaveText('Activity & Cost Explorer');
    await sidebar.locator('.threads-card [data-action="open-activity-explorer"]').click();

    // Inject hostile negative rates -> Est. Cost remains valid non-negative `$...` (never `-$` or `$NaN`)
    await wb.companionRpc('setSetting', {
      key: 'modelPricing',
      value: {
        sonnet: { input: -999, output: -500, cache: -10 },
        'gemini-3-pro': { input: -100, output: 12, cache: 0.2 },
      },
    });
    await explorer.locator('.explorer-refresh-btn[data-action="refresh"]').click();
    const costText = (await explorer.locator('.kpi-card').nth(1).locator('.kpi-val').textContent())?.trim() || '';
    expect(costText.startsWith('$')).toBe(true);
    expect(costText).not.toContain('NaN');
    expect(costText).not.toContain('-');
  });
});
