import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';

export interface SandboxOpenedUrlRecord {
  url: string;
  ts: number;
}

function getSandboxRoot(): string | null {
  const raw = process.env.AG_SWITCHER_SANDBOX_ROOT?.trim();
  return raw ? raw : null;
}

function getWindowSlot(): string {
  return process.env.AG_E2E_WINDOW_SLOT?.trim() || 'win-0';
}

let atomicWriteSeq = 0;

function writeAtomicUtf8(targetPath: string, content: string): void {
  const dir = path.dirname(targetPath);
  fs.mkdirSync(dir, { recursive: true });
  const tmpPath = `${targetPath}.tmp.${process.pid}.${Date.now()}.${++atomicWriteSeq}`;
  fs.writeFileSync(tmpPath, content, 'utf8');
  for (let attempt = 1; attempt <= 6; attempt++) {
    try {
      fs.renameSync(tmpPath, targetPath);
      return;
    } catch (err) {
      if (attempt === 6) {
        try {
          fs.unlinkSync(tmpPath);
        } catch {
          // Best-effort cleanup of orphaned temp file
        }
        throw err;
      }
    }
  }
}

/**
 * Opens an external URL in production, or records `{ url, ts }` inside
 * `<sandbox>/slots/<slot>/opened-urls.json` under `AG_SWITCHER_SANDBOX_ROOT`
 * so E2E tests never launch the developer's host OS browser.
 */
export async function openExternalUrl(rawUrl: string): Promise<boolean> {
  const sandboxRoot = getSandboxRoot();
  if (sandboxRoot) {
    const logPath = path.join(sandboxRoot, 'slots', getWindowSlot(), 'opened-urls.json');
    let existing: SandboxOpenedUrlRecord[] = [];
    if (fs.existsSync(logPath)) {
      try {
        const parsed = JSON.parse(fs.readFileSync(logPath, 'utf8'));
        if (Array.isArray(parsed)) {
          existing = parsed as SandboxOpenedUrlRecord[];
        }
      } catch {
        existing = [];
      }
    }
    existing.push({ url: rawUrl, ts: Date.now() });
    writeAtomicUtf8(logPath, JSON.stringify(existing, null, 2));
    return true;
  }
  return vscode.env.openExternal(vscode.Uri.parse(rawUrl));
}

/**
 * Writes text to the OS clipboard in production, or to `<sandbox>/clipboard.txt`
 * under `AG_SWITCHER_SANDBOX_ROOT` (matching `core/src/utils/clipboard.rs`).
 */
export async function writeClipboardText(text: string): Promise<void> {
  const sandboxRoot = getSandboxRoot();
  if (sandboxRoot) {
    const clipPath = path.join(sandboxRoot, 'clipboard.txt');
    writeAtomicUtf8(clipPath, text);
    return;
  }
  await vscode.env.clipboard.writeText(text);
}

/**
 * Mirrors redacted OutputChannel lines into `<sandbox>/slots/<slot>/output.log`
 * strictly when `AG_SWITCHER_SANDBOX_ROOT` is set, enabling zero-leakage E2E assertions.
 */
export function appendSandboxOutputLog(redactedLine: string): void {
  const sandboxRoot = getSandboxRoot();
  if (!sandboxRoot) return;
  try {
    const logPath = path.join(sandboxRoot, 'slots', getWindowSlot(), 'output.log');
    fs.mkdirSync(path.dirname(logPath), { recursive: true });
    fs.appendFileSync(logPath, `${redactedLine}\n`, 'utf8');
  } catch {
    // Non-fatal in sandbox diagnostics
  }
}
