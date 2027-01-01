/**
 * Defense-in-depth secret redaction before writing to OutputChannel,
 * error banners, or VS Code notifications.
 */

const SECRET_RULES: ReadonlyArray<[RegExp, string]> = [
  // Google OAuth access tokens (ya29.*)
  [/\bya29\.[A-Za-z0-9._-]{6,}/g, 'ya29.[REDACTED]'],
  // Google OAuth refresh tokens (1//*)
  [/\b1\/\/[A-Za-z0-9._-]{6,}/g, '1//[REDACTED]'],
  // JWTs (eyJ*.*.sig)
  [/\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}(?:\.[A-Za-z0-9_-]*)?/g, 'eyJ[REDACTED]'],
  // API & OAuth client keys (sk-*, agk_*, GOCSPX-*, AIza*)
  [/\bsk-[A-Za-z0-9_-]{6,}/g, 'sk-[REDACTED]'],
  [/\bagk_[A-Za-z0-9_-]{4,}/g, 'agk_[REDACTED]'],
  [/\bGOCSPX-[A-Za-z0-9_-]{6,}/g, 'GOCSPX-[REDACTED]'],
  [/\bAIza[A-Za-z0-9_-]{12,}/g, 'AIza[REDACTED]'],
  // Authorization Bearer tokens
  [/(\bBearer\s+)[A-Za-z0-9._~+/=-]{6,}/gi, '$1[REDACTED]'],
  // CSRF, admin, client_secret, and OAuth token key/value pairs in JSON, headers, or query params
  [
    /((?:client_secret|csrf[_-]?token|x-codeium-csrf-token|x-ag-admin-token|refresh_token|access_token|id_token|api_key|admin_token)["']?\s*[:=]\s*["']?)([^"'\s,&;}\]]+)/gi,
    '$1[REDACTED]',
  ],
];

export function redactSecrets(text: string): string {
  if (!text) return text;
  let sanitized = text;
  for (const [pattern, replacement] of SECRET_RULES) {
    sanitized = sanitized.replace(pattern, replacement);
  }
  return sanitized;
}
