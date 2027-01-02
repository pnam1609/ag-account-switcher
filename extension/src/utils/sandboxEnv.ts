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

const MAX_EXTERNAL_URL_LEN = 32_768;

/**
 * Validates that an external URL is well-formed, free of control/whitespace characters and
 * embedded credentials, and uses `https:` (or loopback `http://127.0.0.1` / `localhost` for local OAuth).
 * Returns the trimmed raw string unmodified so pre-encoded query parameters (`continue=`, `plt=`) stay intact.
 */
export function validateSafeExternalUrl(rawUrl: string): string | null {
  if (typeof rawUrl !== 'string') return null;
  const trimmed = rawUrl.trim();
  if (
    !trimmed ||
    trimmed.length > MAX_EXTERNAL_URL_LEN ||
    /[\s\u0000-\u001f\u007f]/.test(trimmed)
  ) {
    return null;
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.username !== '' || parsed.password !== '') {
      return null;
    }
    if (parsed.protocol === 'https:') {
      return trimmed;
    }
    if (parsed.protocol === 'http:') {
      const host = parsed.hostname.toLowerCase();
      if (host === '127.0.0.1' || host === 'localhost' || host === '[::1]') {
        return trimmed;
      }
    }
    return null;
  } catch {
    return null;
  }
}

/**
 * Launches a validated external URL via VS Code while preserving pre-encoded query parameters
 * (`continue=https%3A%2F%2F...`, `plt=...`). Passing the raw URL string lets VS Code's
 * `ExtHostWindow.openUri(target: URI | string)` forward `uriString` verbatim to `$openUri`
 * instead of decoding and re-encoding nested query components via `vscode.Uri.parse`.
 */
export async function openExternalWithVscode(
  safeUrl: string,
  openExternalFn: (target: vscode.Uri) => Thenable<boolean> = (target) =>
    vscode.env.openExternal(target),
  parseUriFn: (value: string) => vscode.Uri = (value) => vscode.Uri.parse(value, true),
): Promise<boolean> {
  try {
    return await openExternalFn(safeUrl as unknown as vscode.Uri);
  } catch (err) {
    if (err instanceof TypeError) {
      return await openExternalFn(parseUriFn(safeUrl));
    }
    throw err;
  }
}

/**
 * Opens an external URL in production, or records `{ url, ts }` inside
 * `<sandbox>/slots/<slot>/opened-urls.json` under `AG_SWITCHER_SANDBOX_ROOT`
 * so E2E tests never launch the developer's host OS browser.
 */
export async function openExternalUrl(rawUrl: string): Promise<boolean> {
  const safeUrl = validateSafeExternalUrl(rawUrl);
  if (!safeUrl) {
    return false;
  }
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
    existing.push({ url: safeUrl, ts: Date.now() });
    writeAtomicUtf8(logPath, JSON.stringify(existing, null, 2));
    return true;
  }
  return openExternalWithVscode(safeUrl);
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
