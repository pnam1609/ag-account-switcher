import { execFile, spawn, type ChildProcess } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as readline from 'node:readline';
import type * as vscode from 'vscode';
import type {
  ActiveClientsStatus,
  AutoSwitchPoolMode,
  BackupExportReport,
  CaptureSummary,
  ConversationCatalogResponse,
  CopyTokenResponse,
  FallbackRecommendation,
  HubStatusResponse,
  ImportSummary,
  ListResponse,
  OAuthAuthUrlEvent,
  OAuthLoginResult,
  PingResponse,
  QuotaRefreshReport,
  ResponseEnvelope,
  SwitchResponse,
} from './types';
import { redactSecrets } from '../utils/redact';

export class CoreError extends Error {
  constructor(
    public readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = 'CoreError';
  }
}

export interface OAuthLoginHandle {
  promise: Promise<OAuthLoginResult>;
  submitManualInput(rawInput: string): void;
  cancel(): void;
}

const MAX_STDOUT_BYTES = 4 * 1024 * 1024;
const MAX_STDERR_BYTES = 256 * 1024;

function appendCappedStderr(current: string, chunk: string): string {
  const combined = current + chunk;
  if (combined.length <= MAX_STDERR_BYTES) {
    return combined;
  }
  return combined.slice(combined.length - MAX_STDERR_BYTES);
}

export class CoreClient {
  private readonly binaryPath: string;

  constructor(private readonly context: vscode.ExtensionContext) {
    this.binaryPath = this.resolveBinaryPath();
  }

  private resolveBinaryPath(): string {
    const exeName = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
    const platformDir = `${process.platform}-${process.arch}`;

    const candidates = [
      // 1. Universal VSIX layout: extension/bin/<platform>-<arch>/ag-switcher-core(.exe)
      this.context.asAbsolutePath(path.join('bin', platformDir, exeName)),
      // 2. Platform-specific VSIX layout: extension/bin/ag-switcher-core(.exe)
      this.context.asAbsolutePath(path.join('bin', exeName)),
      // 3. Local dev fallbacks (when running F5 directly from repo without copying to bin/)
      path.resolve(this.context.extensionPath, '..', 'core', 'target', 'release', exeName),
      path.resolve(this.context.extensionPath, '..', 'core', 'target', 'debug', exeName),
    ];

    for (const candidate of candidates) {
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }

    return candidates[1];
  }

  public getBinaryPath(): string {
    return this.binaryPath;
  }

  private ensureBinaryExists(): void {
    if (!fs.existsSync(this.binaryPath)) {
      throw new CoreError(
        'CORE_BINARY_MISSING',
        `Core binary not found at ${this.binaryPath}. Run "node scripts/build-local.mjs" to build ag-switcher-core.`,
      );
    }
  }

  public async execJson<T>(args: string[], timeoutMs = 30_000): Promise<T> {
    this.ensureBinaryExists();

    return new Promise<T>((resolve, reject) => {
      execFile(
        this.binaryPath,
        ['--json', ...args],
        {
          timeout: timeoutMs,
          maxBuffer: MAX_STDOUT_BYTES,
          windowsHide: true,
        },
        (error, stdout, stderr) => {
          if (error && (error as NodeJS.ErrnoException).code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER') {
            const detail = redactSecrets(stderr.trim() || error.message);
            reject(
              new CoreError(
                'CORE_BUFFER_EXCEEDED',
                `Core command exceeded output buffer limit: ${detail}`,
              ),
            );
            return;
          }

          if (error && error.killed && error.signal === 'SIGTERM') {
            const detail = redactSecrets(stderr.trim() || error.message);
            reject(
              new CoreError(
                'CORE_TIMEOUT',
                `Core command timed out after ${timeoutMs}ms: ${detail}`,
              ),
            );
            return;
          }

          const trimmed = stdout.trim();
          if (trimmed.length > 0) {
            try {
              const envelope = JSON.parse(trimmed) as ResponseEnvelope<T>;
              if (envelope.ok && envelope.data !== undefined) {
                resolve(envelope.data);
                return;
              }
              if (envelope.error) {
                reject(
                  new CoreError(envelope.error.code, redactSecrets(envelope.error.message)),
                );
                return;
              }
            } catch {
              // Fall through to generic execution error below
            }
          }

          if (error) {
            const detail = redactSecrets(stderr.trim() || error.message);
            reject(new CoreError('CORE_EXEC_FAILED', detail));
            return;
          }

          reject(
            new CoreError(
              'CORE_INVALID_OUTPUT',
              `Unexpected core output: ${redactSecrets(trimmed.slice(0, 300))}`,
            ),
          );
        },
      );
    });
  }

  public ping(ensureCliSharedServer = false): Promise<PingResponse> {
    const args = ensureCliSharedServer ? ['ping', '--ensure-cli-shared-server'] : ['ping'];
    return this.execJson<PingResponse>(args, 5_000);
  }

  public status(passive = false): Promise<ActiveClientsStatus> {
    const args = passive ? ['status', '--passive'] : ['status'];
    return this.execJson<ActiveClientsStatus>(args, 10_000);
  }

  public hubStatus(workspaceDir?: string): Promise<HubStatusResponse> {
    const args = workspaceDir ? ['hub-status', '--workspace', workspaceDir] : ['hub-status'];
    return this.execJson<HubStatusResponse>(args, 10_000);
  }

  public recommendFallback(options: {
    excludeId?: string;
    pool?: AutoSwitchPoolMode | string;
    threshold?: number;
    minGain?: number;
    activePct?: number;
  }): Promise<FallbackRecommendation> {
    const args = ['recommend-fallback'];
    if (options.excludeId) {
      args.push('--exclude', options.excludeId);
    }
    if (options.pool) {
      args.push('--pool', options.pool);
    }
    if (options.threshold !== undefined) {
      args.push('--threshold', String(options.threshold));
    }
    if (options.minGain !== undefined) {
      args.push('--min-gain', String(options.minGain));
    }
    if (options.activePct !== undefined && Number.isFinite(options.activePct)) {
      args.push('--active-pct', String(Math.max(0, Math.min(100, Math.round(options.activePct)))));
    }
    return this.execJson<FallbackRecommendation>(args, 10_000);
  }

  public convCatalog(): Promise<ConversationCatalogResponse> {
    return this.execJson<ConversationCatalogResponse>(['conv-catalog'], 15_000);
  }

  public list(): Promise<ListResponse> {
    return this.execJson<ListResponse>(['list'], 10_000);
  }

  public removeAccount(accountId: string): Promise<{ id: string; removed: boolean }> {
    return this.execJson<{ id: string; removed: boolean }>(['remove', '--id', accountId], 10_000);
  }

  public copyAccountToken(accountId: string): Promise<CopyTokenResponse> {
    return this.execJson<CopyTokenResponse>(['copy-token', '--id', accountId], 10_000);
  }

  public captureCurrent(auto = false): Promise<CaptureSummary> {
    const args = auto ? ['capture', '--auto'] : ['capture'];
    return this.execJson<CaptureSummary>(args, 30_000);
  }

  public switchAccount(
    accountId: string,
    syncWsl = true,
    isAuto = false,
    hostPid: number = process.pid,
    cliAutoSharedServer = true,
  ): Promise<SwitchResponse> {
    const args = ['switch', '--id', accountId, '--host-pid', String(hostPid)];
    if (syncWsl) {
      args.push('--sync-wsl');
    }
    if (isAuto) {
      args.push('--auto');
    }
    if (!cliAutoSharedServer) {
      args.push('--no-cli-auto-shared-server');
    }
    return this.execJson<SwitchResponse>(args, 45_000);
  }

  public refreshQuotas(
    accountId?: string,
    options?: {
      passive?: boolean;
      pollIntervalSecs?: number;
      threshold?: number;
    },
  ): Promise<QuotaRefreshReport> {
    const args = ['quota'];
    if (accountId) {
      args.push('--id', accountId);
    }
    if (options?.passive) {
      args.push('--passive');
      if (options.pollIntervalSecs !== undefined && Number.isFinite(options.pollIntervalSecs)) {
        const clampedInterval = Math.max(30, Math.min(3600, Math.round(options.pollIntervalSecs)));
        args.push('--poll-interval', String(clampedInterval));
      }
      if (options.threshold !== undefined && Number.isFinite(options.threshold)) {
        const clampedThreshold = Math.max(0, Math.min(50, Math.round(options.threshold)));
        args.push('--threshold', String(clampedThreshold));
      }
    }
    return this.execJson<QuotaRefreshReport>(args, 60_000);
  }

  /**
   * Add or merge an account using a refresh_token or credential JSON payload.
   * Passes the secret exclusively over child stdin so it never appears in OS process argv.
   */
  public addAccountByToken(
    tokenInput: string,
    options?: {
      channel?: 'auto' | 'standard' | 'unified' | 'gcp';
      accountId?: string;
      email?: string;
    },
  ): Promise<OAuthLoginResult> {
    this.ensureBinaryExists();

    const args = ['--json', 'add-token'];
    if (options?.channel && options.channel !== 'auto') {
      args.push('--channel', options.channel);
    }
    if (options?.accountId) {
      args.push('--account-id', options.accountId);
    }
    if (options?.email) {
      args.push('--email', options.email);
    }

    return new Promise<OAuthLoginResult>((resolve, reject) => {
      const child = spawn(this.binaryPath, args, {
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
      });
      child.stdin?.on('error', () => undefined);

      const stdoutChunks: Buffer[] = [];
      let stdoutBytes = 0;
      let stderr = '';
      let settled = false;

      const timer = setTimeout(() => {
        if (!settled) {
          settled = true;
          child.stdin?.destroy();
          child.kill();
          reject(new CoreError('CORE_TIMEOUT', 'Timed out while verifying token.'));
        }
      }, 45_000);

      child.stdout?.on('data', (chunk: Buffer) => {
        if (settled) {
          return;
        }
        stdoutBytes += chunk.byteLength;
        if (stdoutBytes > MAX_STDOUT_BYTES) {
          settled = true;
          clearTimeout(timer);
          child.stdin?.destroy();
          child.kill();
          reject(
            new CoreError(
              'CORE_BUFFER_EXCEEDED',
              `add-token exceeded ${MAX_STDOUT_BYTES} byte stdout limit.`,
            ),
          );
          return;
        }
        stdoutChunks.push(chunk);
      });
      child.stderr?.on('data', (chunk: Buffer) => {
        stderr = appendCappedStderr(stderr, chunk.toString('utf8'));
      });

      child.on('error', (err) => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          child.stdin?.destroy();
          reject(new CoreError('CORE_SPAWN_FAILED', redactSecrets(err.message)));
        }
      });

      child.on('close', (code) => {
        if (settled) {
          return;
        }
        settled = true;
        clearTimeout(timer);

        const trimmed = Buffer.concat(stdoutChunks).toString('utf8').trim();
        if (trimmed.length > 0) {
          try {
            const env = JSON.parse(trimmed) as ResponseEnvelope<OAuthLoginResult>;
            if (env.ok && env.data) {
              resolve(env.data);
              return;
            }
            if (env.error) {
              reject(new CoreError(env.error.code, redactSecrets(env.error.message)));
              return;
            }
          } catch {
            // Fall through below
          }
        }
        reject(
          new CoreError(
            'CORE_EXEC_FAILED',
            redactSecrets(stderr.trim()) || `add-token exited with code ${code}`,
          ),
        );
      });

      child.stdin?.end(JSON.stringify({ token_input: tokenInput }));
    });
  }

  /**
   * Interactive OAuth login: streams the first `auth_url` NDJSON line immediately so VS Code can
   * open the user's browser while supporting manual callback URL paste via child stdin.
   */
  public startOAuthLogin(
    channel: 'standard' | 'unified' | 'gcp',
    accountId: string | undefined,
    onAuthUrl: (evt: OAuthAuthUrlEvent) => void,
  ): OAuthLoginHandle {
    this.ensureBinaryExists();

    const args = ['--json', 'oauth-login', '--channel', channel];
    if (accountId) {
      args.push('--account-id', accountId);
    }

    const child: ChildProcess = spawn(this.binaryPath, args, {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    });
    child.stdin?.on('error', () => undefined);

    let settled = false;
    let stderrBuf = '';
    let rl: readline.Interface | undefined;

    const cleanupStreams = (destroyStdin = false) => {
      if (rl) {
        rl.close();
        rl = undefined;
      }
      if (child.stdin && !child.stdin.destroyed) {
        try {
          if (destroyStdin) {
            child.stdin.destroy();
          } else {
            child.stdin.end();
          }
        } catch {
          // Ignore broken pipe if child already exited
        }
      }
    };

    const promise = new Promise<OAuthLoginResult>((resolve, reject) => {
      const finishResolve = (data: OAuthLoginResult) => {
        if (!settled) {
          settled = true;
          cleanupStreams();
          resolve(data);
        }
      };
      const finishReject = (err: Error) => {
        if (!settled) {
          settled = true;
          cleanupStreams();
          reject(err);
        }
      };

      child.stderr?.on('data', (chunk: Buffer) => {
        stderrBuf = appendCappedStderr(stderrBuf, chunk.toString('utf8'));
      });

      if (child.stdout) {
        rl = readline.createInterface({ input: child.stdout });
        rl.on('line', (line) => {
          const trimmed = line.trim();
          if (!trimmed) {
            return;
          }
          try {
            const parsed = JSON.parse(trimmed) as Record<string, unknown>;
            if (parsed.event === 'auth_url' && typeof parsed.auth_url === 'string') {
              onAuthUrl(parsed as unknown as OAuthAuthUrlEvent);
              return;
            }
            if ('ok' in parsed) {
              const env = parsed as unknown as ResponseEnvelope<OAuthLoginResult>;
              if (env.ok && env.data) {
                finishResolve(env.data);
              } else if (env.error) {
                finishReject(new CoreError(env.error.code, redactSecrets(env.error.message)));
              }
            }
          } catch {
            // Ignore non-JSON noise
          }
        });
      }

      child.on('error', (err) => {
        finishReject(new CoreError('CORE_SPAWN_FAILED', redactSecrets(err.message)));
      });

      child.on('close', (code) => {
        if (!settled) {
          const detail = redactSecrets(stderrBuf.trim()) || `OAuth process exited with code ${code}`;
          finishReject(new CoreError('OAUTH_ABORTED', detail));
        }
      });
    });

    return {
      promise,
      submitManualInput(rawInput: string) {
        if (!settled && child.stdin && !child.stdin.destroyed && child.stdin.writable) {
          child.stdin.write(`${JSON.stringify({ manual_input: rawInput })}\n`);
        }
      },
      cancel() {
        cleanupStreams(true);
        if (!child.killed) {
          child.kill();
        }
      },
    };
  }

  private execJsonWithStdin<T>(
    args: string[],
    stdinPayload: string | undefined,
    timeoutMs: number,
    timeoutMessage: string,
  ): Promise<T> {
    this.ensureBinaryExists();

    return new Promise<T>((resolve, reject) => {
      const child = spawn(this.binaryPath, ['--json', ...args], {
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
      });
      child.stdin?.on('error', () => undefined);

      const stdoutChunks: Buffer[] = [];
      let stdoutBytes = 0;
      let stderr = '';
      let settled = false;

      const timer = setTimeout(() => {
        if (!settled) {
          settled = true;
          child.stdin?.destroy();
          child.kill();
          reject(new CoreError('CORE_TIMEOUT', timeoutMessage));
        }
      }, timeoutMs);

      child.stdout?.on('data', (chunk: Buffer) => {
        if (settled) {
          return;
        }
        stdoutBytes += chunk.byteLength;
        if (stdoutBytes > MAX_STDOUT_BYTES) {
          settled = true;
          clearTimeout(timer);
          child.stdin?.destroy();
          child.kill();
          reject(
            new CoreError(
              'CORE_BUFFER_EXCEEDED',
              `Core command exceeded ${MAX_STDOUT_BYTES} byte stdout limit.`,
            ),
          );
          return;
        }
        stdoutChunks.push(chunk);
      });
      child.stderr?.on('data', (chunk: Buffer) => {
        stderr = appendCappedStderr(stderr, chunk.toString('utf8'));
      });

      child.on('error', (err) => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          child.stdin?.destroy();
          reject(new CoreError('CORE_SPAWN_FAILED', redactSecrets(err.message)));
        }
      });

      child.on('close', (code) => {
        if (settled) {
          return;
        }
        settled = true;
        clearTimeout(timer);

        const trimmed = Buffer.concat(stdoutChunks).toString('utf8').trim();
        if (trimmed.length > 0) {
          try {
            const env = JSON.parse(trimmed) as ResponseEnvelope<T>;
            if (env.ok && env.data !== undefined) {
              resolve(env.data);
              return;
            }
            if (env.error) {
              reject(new CoreError(env.error.code, redactSecrets(env.error.message)));
              return;
            }
          } catch {
            // Fall through below
          }
        }
        reject(
          new CoreError(
            'CORE_EXEC_FAILED',
            redactSecrets(stderr.trim()) || `${args[0] ?? 'core'} exited with code ${code}`,
          ),
        );
      });

      if (stdinPayload !== undefined) {
        child.stdin?.end(stdinPayload);
      } else {
        child.stdin?.end();
      }
    });
  }

  /**
   * Export an Argon2id + AES-256-GCM encrypted portable backup archive.
   * Passes the passphrase exclusively over child stdin so it never appears in OS process argv.
   */
  public exportBackup(outPath: string, passphrase: string): Promise<BackupExportReport> {
    return this.execJsonWithStdin<BackupExportReport>(
      ['export-backup', '--out', outPath],
      JSON.stringify({ passphrase }),
      30_000,
      'Timed out while encrypting account backup.',
    );
  }

  /**
   * Import an encrypted (`v3`) or legacy (`v2`) portable backup archive.
   * Passes any decryption passphrase exclusively over child stdin (never in OS process argv).
   */
  public importBackup(inPath: string, passphrase?: string): Promise<ImportSummary> {
    const payload = passphrase !== undefined ? JSON.stringify({ passphrase }) : undefined;
    return this.execJsonWithStdin<ImportSummary>(
      ['import-backup', '--in', inPath],
      payload,
      30_000,
      'Timed out while importing account backup.',
    );
  }
}
