#!/usr/bin/env node
/**
 * Generates a 3-OS Markdown Evidence Summary from Playwright's JSON report
 * (`extension/test-results/e2e-summary.json`) + captured Workbench PNG screenshots
 * (`extension/test-results/evidence/*.png`), writing both an artifact Markdown file
 * and appending to GitHub Actions `$GITHUB_STEP_SUMMARY` when running in CI.
 *
 * CRLF-safe: uses `/\r?\n/` exclusively (never raw `.split('\n')`).
 */

import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');
const extDir = path.join(repoRoot, 'extension');

function findArg(flag, fallback) {
  const idx = process.argv.indexOf(flag);
  if (idx !== -1 && idx + 1 < process.argv.length) {
    return process.argv[idx + 1];
  }
  return fallback;
}

const osLabel = findArg('--os', process.env.RUNNER_OS || process.platform);
const modeLabel = findArg('--mode', 'Hermetic Sandbox');
const reportPath = findArg(
  '--report',
  path.join(extDir, 'test-results', 'e2e-summary.json'),
);
const evidenceDir = path.join(extDir, 'test-results', 'evidence');
fs.mkdirSync(evidenceDir, { recursive: true });

if (!fs.existsSync(reportPath)) {
  const msg = `### Real-VS-Code Playwright E2E (${osLabel} — ${modeLabel})\n\n> ⚠️ Report file not found at \`${path.relative(repoRoot, reportPath)}\`.\n`;
  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${msg}\n`, 'utf8');
  }
  console.warn(msg.trim());
  process.exit(0);
}

const report = JSON.parse(fs.readFileSync(reportPath, 'utf8'));

/** @type {Map<string, { passed: number; skipped: number; failed: number; durationMs: number }>} */
const byFile = new Map();
let totalPassed = 0;
let totalSkipped = 0;
let totalFailed = 0;
let totalDurationMs = 0;

function walkSuite(suite, fallbackFile = '') {
  const fileKey = path.basename(suite.file || fallbackFile || 'unknown.e2e.ts');
  for (const spec of suite.specs || []) {
    const specFile = path.basename(spec.file || fileKey);
    let bucket = byFile.get(specFile);
    if (!bucket) {
      bucket = { passed: 0, skipped: 0, failed: 0, durationMs: 0 };
      byFile.set(specFile, bucket);
    }

    for (const testEntry of spec.tests || []) {
      const status = testEntry.status; // 'expected' | 'skipped' | 'unexpected' | 'flaky'
      const results = Array.isArray(testEntry.results) ? testEntry.results : [];
      const dur = results.reduce((acc, r) => acc + (Number(r.duration) || 0), 0);
      bucket.durationMs += dur;
      totalDurationMs += dur;

      if (status === 'skipped') {
        bucket.skipped += 1;
        totalSkipped += 1;
      } else if (status === 'expected' || status === 'flaky') {
        bucket.passed += 1;
        totalPassed += 1;
      } else {
        bucket.failed += 1;
        totalFailed += 1;
      }
    }
  }
  for (const child of suite.suites || []) {
    walkSuite(child, suite.file || fallbackFile);
  }
}

for (const rootSuite of report.suites || []) {
  walkSuite(rootSuite, rootSuite.file || '');
}

const pngFiles = fs.existsSync(evidenceDir)
  ? fs
      .readdirSync(evidenceDir)
      .filter((f) => f.toLowerCase().endsWith('.png'))
      .sort()
  : [];

const overallBadge =
  totalFailed === 0 ? '✅ PASS' : `❌ FAIL (${totalFailed} failed)`;
const totalSec = (totalDurationMs / 1000).toFixed(1);

const lines = [
  `### ${overallBadge} — Real-VS-Code Playwright E2E Evidence (${osLabel} · ${modeLabel})`,
  '',
  `| OS / Arch | Passed | Skipped | Failed | Test Duration | Evidence Screenshots |`,
  `| :--- | :-: | :-: | :-: | :-: | :-: |`,
  `| \`${osLabel}\` (\`${process.arch}\`, Node \`${process.version}\`) | **${totalPassed}** | ${totalSkipped} | **${totalFailed}** | \`${totalSec}s\` | \`${pngFiles.length}\` PNG(s) |`,
  '',
  `| Feature E2E Spec Suite | Passed | Skipped | Failed | Duration | Status |`,
  `| :--- | :-: | :-: | :-: | :-: | :-: |`,
];

for (const [specName, stats] of [...byFile.entries()].sort((a, b) =>
  a[0].localeCompare(b[0]),
)) {
  const rowStatus =
    stats.failed > 0
      ? '❌ Failed'
      : stats.passed === 0 && stats.skipped > 0
        ? '⏭️ Skipped (Secret-Gated)'
        : '✅ Passed';
  lines.push(
    `| \`${specName}\` | ${stats.passed} | ${stats.skipped} | ${stats.failed} | \`${(stats.durationMs / 1000).toFixed(1)}s\` | ${rowStatus} |`,
  );
}

if (pngFiles.length > 0) {
  lines.push('');
  lines.push(
    `**Captured Workbench & Webview Evidence Screenshots (\`e2e-evidence-*\` artifact):** ${pngFiles.map((f) => `\`${f}\``).join(', ')}`,
  );
}

lines.push('');
const markdown = lines.join('\n');

const safeOs = String(osLabel).replace(/[^a-zA-Z0-9_-]+/g, '-');
const outSummaryPath = path.join(evidenceDir, `SUMMARY-${safeOs}.md`);
fs.writeFileSync(outSummaryPath, markdown, 'utf8');

if (process.env.GITHUB_STEP_SUMMARY) {
  fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${markdown}\n`, 'utf8');
}

for (const line of markdown.split(/\r?\n/)) {
  console.log(line);
}
