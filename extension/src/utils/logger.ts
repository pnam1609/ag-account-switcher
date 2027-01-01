/**
 * Secret-safe OutputChannel logging facade for Extension Host modules.
 */

import type * as vscode from 'vscode';
import { isDiagEnabled } from '../constants';
import { redactSecrets } from './redact';
import { appendSandboxOutputLog } from './sandboxEnv';

type OutputSink = vscode.OutputChannel;

export enum LogLevel {
  ERROR = 3,
  WARN = 2,
  INFO = 1,
  DEBUG = 0,
  DIAG = -1,
}

export interface ScopedLogger {
  diag(message: string, ...details: unknown[]): void;
  debug(message: string, ...details: unknown[]): void;
  info(message: string, ...details: unknown[]): void;
  warn(message: string, ...details: unknown[]): void;
  error(message: string, ...details: unknown[]): void;
}

const LEVEL_TAG_MAP = new Map<LogLevel, string>([
  [LogLevel.ERROR, 'ERROR'],
  [LogLevel.WARN, 'WARN'],
  [LogLevel.INFO, 'INFO'],
  [LogLevel.DEBUG, 'DEBUG'],
  [LogLevel.DIAG, 'DIAG'],
]);

const sinkState: {
  channel: OutputSink | null;
  floor: LogLevel;
} = {
  channel: null,
  floor: LogLevel.INFO,
};

function renderArg(value: unknown): string {
  return value instanceof Error ? value.message : String(value);
}

function formatLogEntry(
  scope: string,
  level: LogLevel,
  message: string,
  details: readonly unknown[],
): string {
  const clock = new Date().toISOString().substring(11, 23);
  const tag = LEVEL_TAG_MAP.get(level) ?? 'INFO';
  const extra = details.length > 0 ? ` ${details.map(renderArg).join(' ')}` : '';
  return redactSecrets(`[${clock}] [${tag}] [${scope}] ${message}${extra}`);
}

function dispatchToSink(
  scope: string,
  level: LogLevel,
  message: string,
  details: readonly unknown[],
): void {
  if (!sinkState.channel) return;
  if (level !== LogLevel.DIAG && level < sinkState.floor) return;
  const entry = formatLogEntry(scope, level, message, details);
  sinkState.channel.appendLine(entry);
  appendSandboxOutputLog(entry);
}

export function attachOutputChannel(
  channel: OutputSink,
  level: LogLevel = LogLevel.INFO,
): vscode.Disposable {
  sinkState.channel = channel;
  sinkState.floor = level;
  return {
    dispose: () => {
      if (sinkState.channel === channel) {
        sinkState.channel = null;
      }
    },
  };
}

export function appendSafeLog(channel: OutputSink | null, line: string): void {
  if (!channel) return;
  const redacted = redactSecrets(line);
  channel.appendLine(redacted);
  appendSandboxOutputLog(redacted);
}

export function createLogger(module: string): ScopedLogger {
  return {
    diag: (message, ...details) => {
      if (isDiagEnabled()) dispatchToSink(module, LogLevel.DIAG, message, details);
    },
    debug: (message, ...details) => dispatchToSink(module, LogLevel.DEBUG, message, details),
    info: (message, ...details) => dispatchToSink(module, LogLevel.INFO, message, details),
    warn: (message, ...details) => dispatchToSink(module, LogLevel.WARN, message, details),
    error: (message, ...details) => dispatchToSink(module, LogLevel.ERROR, message, details),
  };
}
