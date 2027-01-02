import * as os from 'node:os';

/**
 * Defense-in-depth secret redaction before writing to OutputChannel,
 * error banners, or VS Code notifications.
 * Kept at strict parity with `core/src/utils/redact.rs`.
 */

const SECRET_KEY_GROUP =
  '(?:client_?secret|csrf[_-]?token|x-codeium-csrf-token|x-ag-admin-token|refresh_?token|access_?token|id_?token|api_?key|admin_?token|passphrase)';

// Matches backslash-escaped JSON values (`\"...\"`, `\'...\'`), standard quoted values (`"..."`, `'...'`),
// or unquoted query/header/form values (stopping cleanly at delimiters, escaped quotes/newlines, or
// preserving existing `[REDACTED]` markers idempotently without swallowing enclosing `]`).
const SECRET_KV_RE = new RegExp(
  `(?<![A-Za-z0-9_-])(${SECRET_KEY_GROUP})(?:\\\\?["'])?\\s*([:=])\\s*(?:(\\\\["'])([^]*?)(?=\\3|$)|(["'])((?:\\\\.|(?!\\5).)*)(?=\\5|$)|(\\[REDACTED\\]|(?:(?!\\\\["'nrt])[^"'\\s,&;}\\]\\)])+))`,
  'gi',
);

// Matches OAuth authorization codes `code=4/...` and `code=4%2f...` (quoted, escaped-quoted, or unquoted)
// without clobbering numeric HTTP status codes (`code=400`, `code=403`) or string error codes.
const OAUTH_CODE_KV_RE = new RegExp(
  `(?<![A-Za-z0-9_-])(code(?:\\\\?["'])?\\s*[:=]\\s*(?:\\\\?["'])?)(?:4\\/|4%2f)(?:(?!\\\\["'nrt])[^"'\\s,&;}\\]\\)])+`,
  'gi',
);

const SECRET_RULES: ReadonlyArray<[RegExp, string]> = [
  // Google OAuth access tokens (ya29.*)
  [/\bya29\.[A-Za-z0-9._-]{6,}/g, 'ya29.[REDACTED]'],
  // Google OAuth refresh tokens (1//* and URL-encoded 1%2F%2F* / 1%2f%2f*)
  [/\b1\/\/[A-Za-z0-9._-]{6,}/g, '1//[REDACTED]'],
  [/\b1%2f%2f(?:[A-Za-z0-9._-]|%(?:2f|2b|3d))+(?<!\.)/gi, '1//[REDACTED]'],
  // JWTs (eyJ*.*.sig)
  [/\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}(?:\.[A-Za-z0-9_-]*)?/g, 'eyJ[REDACTED]'],
  // API & OAuth client keys (sk-*, agk_*, GOCSPX-*, AIza*)
  [/(?<![A-Za-z0-9_-])sk-[A-Za-z0-9_-]{6,}/g, 'sk-[REDACTED]'],
  [/(?<![A-Za-z0-9_-])agk_[A-Za-z0-9_-]{4,}/g, 'agk_[REDACTED]'],
  [/(?<![A-Za-z0-9_-])GOCSPX-[A-Za-z0-9_-]{6,}/g, 'GOCSPX-[REDACTED]'],
  [/(?<![A-Za-z0-9_-])AIza[A-Za-z0-9_-]{12,}/g, 'AIza[REDACTED]'],
  // Authorization Bearer tokens (do not re-wrap already redacted `[REDACTED]`)
  [/(\bBearer[ \t]+)(?!\[REDACTED\])[A-Za-z0-9._~+/=-]{6,}/gi, '$1[REDACTED]'],
];

function redactSecretKvPairs(input: string): string {
  // Replace secret KV values while preserving original key, quoting style, and delimiter.
  const afterKv = input.replace(
    SECRET_KV_RE,
    (
      match,
      _key: string,
      _sep: string,
      escQuote: string | undefined,
      escVal: string | undefined,
      stdQuote: string | undefined,
      stdVal: string | undefined,
      unquotedVal: string | undefined,
    ) => {
      if (escQuote !== undefined) {
        if (!escVal) return match;
        const prefixLen = match.length - escVal.length;
        return `${match.slice(0, prefixLen)}[REDACTED]`;
      }
      if (stdQuote !== undefined) {
        if (!stdVal) return match;
        const prefixLen = match.length - stdVal.length;
        return `${match.slice(0, prefixLen)}[REDACTED]`;
      }
      if (unquotedVal !== undefined) {
        const prefixLen = match.length - unquotedVal.length;
        return `${match.slice(0, prefixLen)}[REDACTED]`;
      }
      return match;
    },
  );

  return afterKv.replace(OAUTH_CODE_KV_RE, (match, prefix: string) => {
    const val = match.slice(prefix.length);
    const body = val.startsWith('4/') ? val.slice(2) : val.slice(4);
    const trimmedBody = body.replace(/\.+$/, '');
    if (trimmedBody.length === 0) {
      return match;
    }
    const trailingDots = body.slice(trimmedBody.length);
    return `${prefix}[REDACTED]${trailingDots}`;
  });
}

export function redactSecrets(text: string): string {
  if (!text) return text;
  let sanitized = redactSecretKvPairs(text);
  for (const [pattern, replacement] of SECRET_RULES) {
    sanitized = sanitized.replace(pattern, replacement);
  }
  return sanitized;
}

const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g;
const URL_ENCODED_EMAIL_RE = /\b[A-Za-z0-9._%+-]+%40[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/gi;
const CLI_CSRF_FLAG_RE =
  /(--?csrf[_-]?token(?:\s+|=))(?:(["'])(?!\[REDACTED\]\2)(?:\\.|(?!\2).)+\2|(?!\[REDACTED\])[^\s"'&;}\]]+)/gi;
const POSIX_HOME_RE = /(\/(?:home|Users)\/)([^/\s"'\\,:;}\])]+)(?=[/\\\s"',:;}\])]|$)/gm;
const WIN_HOME_RE =
  /([A-Za-z]:(?:\\\\|\\|\/)Users(?:\\\\|\\|\/))([^/\\\s"',:;}\])]+)(?=(?:\\\\|\\|\/|\s|["',:;}\])])|$)/gim;

function escapeRegExp(literal: string): string {
  return literal.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function replacePathVariants(
  input: string,
  rawPath: string,
  replacement: string,
): string {
  const trimmed = rawPath.trim().replace(/[\\/]+$/, '');
  if (!trimmed || trimmed.length < 2) {
    return input;
  }

  const slashFwd = trimmed.replace(/\\/g, '/');
  const slashBack = trimmed.replace(/\//g, '\\');
  const slashEscBack = slashBack.replace(/\\/g, '\\\\');
  const variants = Array.from(new Set([trimmed, slashEscBack, slashBack, slashFwd])).sort(
    (a, b) => b.length - a.length,
  );
  const caseInsensitive = /^[A-Za-z]:/.test(trimmed);

  let out = input;
  for (const variant of variants) {
    const re = new RegExp(escapeRegExp(variant), caseInsensitive ? 'gi' : 'g');
    out = out.replace(re, replacement);
  }
  return out;
}

export interface DiagnosticRedactionOptions {
  homeDir?: string;
  workspaceDirs?: readonly string[];
}

/**
 * Redacts a diagnostic report for clipboard/GitHub Issue sharing:
 * runs `redactSecrets`, scrubs CLI `--csrf-token` values, masks workspace directories (`[WORKSPACE]`),
 * replaces OS user home paths (`~` across forward/backslash/escaped forms & POSIX/Windows user dirs),
 * and masks all email addresses (`[EMAIL]`).
 */
export function redactDiagnosticReport(
  text: string,
  options?: DiagnosticRedactionOptions,
): string {
  if (!text) return text;
  let sanitized = redactSecrets(text);
  sanitized = sanitized.replace(
    CLI_CSRF_FLAG_RE,
    (_match, flag: string, quote: string | undefined) =>
      quote ? `${flag}${quote}[REDACTED]${quote}` : `${flag}[REDACTED]`,
  );

  const workspaceDirs = (options?.workspaceDirs ?? [])
    .filter((d): d is string => typeof d === 'string' && d.trim().length > 0)
    .sort((a, b) => b.length - a.length);
  for (const wsDir of workspaceDirs) {
    sanitized = replacePathVariants(sanitized, wsDir, '[WORKSPACE]');
  }

  const homeDir = options?.homeDir ?? os.homedir();
  if (homeDir) {
    sanitized = replacePathVariants(sanitized, homeDir, '~');
  }

  sanitized = sanitized.replace(POSIX_HOME_RE, '~');
  sanitized = sanitized.replace(WIN_HOME_RE, '~');
  sanitized = sanitized.replace(EMAIL_RE, '[EMAIL]');
  sanitized = sanitized.replace(URL_ENCODED_EMAIL_RE, '[EMAIL]');

  return redactSecrets(sanitized);
}
