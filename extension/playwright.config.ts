import { defineConfig } from '@playwright/test';

const isCI = Boolean(process.env.CI);
const isWin = process.platform === 'win32';

export default defineConfig({
  testDir: './e2e/specs',
  testMatch: /.*\.e2e\.ts$/,
  // Single worker ensures VS Code Electron instances, QuickInput focus, and file RPC never collide.
  workers: 1,
  fullyParallel: false,
  forbidOnly: isCI,
  retries: isCI ? 1 : 0,
  timeout: isWin ? 120_000 : 90_000,
  expect: {
    timeout: isCI || isWin ? 12_000 : 8_000,
  },
  outputDir: './test-results/artifacts',
  reporter: isCI
    ? [
        ['github'],
        ['list'],
        ['html', { outputFolder: 'playwright-report', open: 'never' }],
        ['json', { outputFile: 'test-results/e2e-summary.json' }],
      ]
    : [
        ['list'],
        ['json', { outputFile: 'test-results/e2e-summary.json' }],
      ],
  use: {
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'retain-on-failure',
  },
});
