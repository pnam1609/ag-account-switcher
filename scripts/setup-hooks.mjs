#!/usr/bin/env node
/**
 * Zero-dependency Git pre-push hook installer for AG Account Switcher.
 *
 * Uses native `git config core.hooksPath .githooks` instead of third-party
 * `husky` / `package.json` `"prepare"` lifecycle hooks so the repository stays
 * 100% compliant with Supply-Chain Security Gate SUP-001.
 */
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');
const prePushHook = path.join(repoRoot, '.githooks', 'pre-push');

if (!fs.existsSync(prePushHook)) {
  console.error(`Missing hook file: ${prePushHook}`);
  process.exit(1);
}

// Normalize .githooks/pre-push to LF so POSIX sh on Linux/macOS/Git-for-Windows never chokes on CRLF.
const rawHook = fs.readFileSync(prePushHook, 'utf8').split(/\r?\n/).join('\n');
fs.writeFileSync(prePushHook, rawHook, 'utf8');
if (process.platform !== 'win32') {
  fs.chmodSync(prePushHook, 0o755);
}

execFileSync('git', ['config', 'core.hooksPath', '.githooks'], {
  cwd: repoRoot,
  stdio: 'inherit',
});

const configured = execFileSync('git', ['config', '--get', 'core.hooksPath'], {
  cwd: repoRoot,
  encoding: 'utf8',
}).trim();

console.log(`Configured Git core.hooksPath -> ${configured}`);
console.log('Pre-push verification gate is active (`node scripts/verify-pre-push.mjs`).');
