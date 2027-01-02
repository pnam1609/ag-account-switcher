/**
 * Loopback Connect/JSON transport for querying the local Antigravity Language Server.
 * Hub endpoint & CSRF token discovery remain exclusively owned by the Rust sidecar.
 */

import * as http from 'node:http';
import * as https from 'node:https';
import { DEFAULT_LS_TIMEOUT_MS, LS_SERVICE_PATH } from '../constants';
import type { ServerInfo } from '../core/types';
import { redactSecrets } from './redact';

type JsonPayload = Record<string, unknown>;

const LOOPBACK_HOST = '127.0.0.1';
const ERROR_SNIPPET_LIMIT = 200;
const ERROR_REDACT_PREFIX_LIMIT = 2_048;
const MAX_LS_RESPONSE_BYTES = 32 * 1024 * 1024;

function resolveRpcPath(rpcMethod: string): string {
  return rpcMethod.startsWith('/') ? rpcMethod : `${LS_SERVICE_PATH}/${rpcMethod}`;
}

function buildRequestOptions(
  endpoint: ServerInfo,
  rpcMethod: string,
  contentLength: number,
  timeoutMs: number,
): https.RequestOptions {
  const base: https.RequestOptions = {
    host: LOOPBACK_HOST,
    port: endpoint.port,
    path: resolveRpcPath(rpcMethod),
    method: 'POST',
    timeout: timeoutMs,
    headers: {
      'X-Codeium-Csrf-Token': endpoint.csrfToken,
      'Connect-Protocol-Version': '1',
      'Content-Length': contentLength,
      'Content-Type': 'application/json',
    },
  };
  if (endpoint.protocol === 'https') {
    base.rejectUnauthorized = false;
  }
  return base;
}

function parseJsonSafely(rawText: string): unknown {
  try {
    return JSON.parse(rawText) as unknown;
  } catch {
    return null;
  }
}

export function callLsJson(
  endpoint: ServerInfo,
  rpcMethod: string,
  payload: JsonPayload = {},
  timeoutMs: number = DEFAULT_LS_TIMEOUT_MS,
): Promise<unknown> {
  const encodedBody = Buffer.from(JSON.stringify(payload), 'utf8');
  const options = buildRequestOptions(endpoint, rpcMethod, encodedBody.byteLength, timeoutMs);
  const requestFn = endpoint.protocol === 'https' ? https.request : http.request;

  return new Promise((resolve, reject) => {
    let settled = false;
    const finishResolve = (value: unknown) => {
      if (settled) return;
      settled = true;
      resolve(value);
    };
    const finishReject = (reason: string) => {
      if (settled) return;
      settled = true;
      reject(new Error(redactSecrets(reason)));
    };

    const req = requestFn(options, (response) => {
      const chunks: Buffer[] = [];
      let totalBytes = 0;
      response.on('data', (piece: Buffer | string) => {
        if (settled) return;
        const buf = typeof piece === 'string' ? Buffer.from(piece, 'utf8') : piece;
        totalBytes += buf.byteLength;
        if (totalBytes > MAX_LS_RESPONSE_BYTES) {
          req.destroy();
          finishReject(`${rpcMethod} response exceeded ${MAX_LS_RESPONSE_BYTES} byte limit`);
          return;
        }
        chunks.push(buf);
      });
      response.on('error', (err) => finishReject(err.message));
      response.on('end', () => {
        if (settled) return;
        const statusCode = response.statusCode ?? 0;
        const text = Buffer.concat(chunks).toString('utf8');
        if (statusCode >= 200 && statusCode < 300) {
          finishResolve(parseJsonSafely(text));
          return;
        }
        const safeSnippet = redactSecrets(text.slice(0, ERROR_REDACT_PREFIX_LIMIT)).slice(
          0,
          ERROR_SNIPPET_LIMIT,
        );
        finishReject(`${rpcMethod} HTTP ${statusCode}: ${safeSnippet}`);
      });
    });

    req.on('error', (err) => finishReject(err.message));
    req.on('timeout', () => {
      req.destroy();
      finishReject(`${rpcMethod} timeout`);
    });

    req.end(encodedBody);
  });
}
