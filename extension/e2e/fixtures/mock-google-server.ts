import * as http from 'node:http';
import { URL, URLSearchParams } from 'node:url';

export interface MockGoogleHelpLink {
  description: string;
  url: string;
}

export interface MockGoogleRequestRecord {
  method: string;
  pathname: string;
  email?: string;
  query: string;
}

export interface MockGoogleAccountSeed {
  refreshToken: string;
  email: string;
  name: string;
  tier: string;
  tierId?: string;
  emptyPaidTier?: boolean;
  projectId: string;
  gemini5h: number;
  gemini7d: number;
  claude5h: number;
  claude7d: number;
  validationBlocked?: boolean;
  loadCodeAssistIneligibleValidation?: boolean;
  validationUrl?: string | null;
  validationUrlMode?: 'metadata' | 'help_links' | 'learn_more' | 'omit';
  validationLearnMoreUrl?: string;
  validationHelpLinks?: MockGoogleHelpLink[];
  suspended?: boolean;
  appealUrl?: string | null;
  appealUrlMode?: 'metadata' | 'omit';
  appealHelpLinks?: MockGoogleHelpLink[];
  genericForbidden?: boolean;
  revokedGrant?: boolean;
  tokenError?: { status: number; error: string; description?: string } | null;
  loadCodeAssistStatus?: number;
  quotaSummaryDelayMs?: number;
  summaryStatus503?: boolean;
  totalOutage?: boolean;
  omitUserInfoEmail?: boolean;
  quotaDelayMs?: number;
}

export const DEFAULT_MOCK_ACCOUNTS: readonly MockGoogleAccountSeed[] = [
  {
    refreshToken: '1//0gE2EAlphaRefreshTokenPrimaryAccount1111111111',
    email: 'alpha.ultra@corp.example',
    name: 'Alpha Ultra Team',
    tier: 'Google AI Ultra',
    projectId: 'ag-e2e-alpha-proj',
    gemini5h: 0.92,
    gemini7d: 0.88,
    claude5h: 0.64,
    claude7d: 0.81,
  },
  {
    refreshToken: '1//0gE2EBetaRefreshTokenStandbyAccount22222222222',
    email: 'beta.pro@corp.example',
    name: 'Beta Pro Standby',
    tier: 'Google AI Pro',
    projectId: 'ag-e2e-beta-proj',
    gemini5h: 0.86,
    gemini7d: 0.91,
    claude5h: 0.89,
    claude7d: 0.85,
  },
  {
    refreshToken: '1//0gE2EGammaRefreshTokenConsumerFree333333333333',
    email: 'gamma.free@gmail.com',
    name: 'Gamma Free Consumer',
    tier: 'Free',
    projectId: 'aicode-consumers',
    gemini5h: 0.44,
    gemini7d: 0.76,
    claude5h: 0.35,
    claude7d: 0.72,
  },
];

function makeUnsignedJwt(payload: Record<string, unknown>): string {
  const b64u = (obj: unknown) =>
    Buffer.from(JSON.stringify(obj), 'utf8')
      .toString('base64')
      .replace(/\+/g, '-')
      .replace(/\//g, '_')
      .replace(/=+$/g, '');
  return `${b64u({ alg: 'RS256', typ: 'JWT' })}.${b64u(payload)}.e2e_mock_sig`;
}

export class MockGoogleCloudServer {
  private server: http.Server | null = null;
  private port = 0;
  private seq = 1;
  private readonly byRefresh = new Map<string, MockGoogleAccountSeed>();
  private readonly byAccess = new Map<string, MockGoogleAccountSeed>();
  private readonly byAuthCode = new Map<string, string>();
  private readonly requestLog: MockGoogleRequestRecord[] = [];
  private nextOAuthCodeRefreshToken = DEFAULT_MOCK_ACCOUNTS[0].refreshToken;
  private stableReset5h = new Date(Date.now() + 4 * 3600_000 + 15 * 60_000).toISOString();
  private stableReset7d = new Date(Date.now() + 5 * 86400_000 + 2 * 3600_000).toISOString();

  constructor() {
    this.resetDefaults();
  }

  public get baseUrl(): string {
    return `http://127.0.0.1:${this.port}`;
  }

  public resetDefaults(): void {
    this.byRefresh.clear();
    this.byAccess.clear();
    this.byAuthCode.clear();
    this.requestLog.length = 0;
    this.nextOAuthCodeRefreshToken = DEFAULT_MOCK_ACCOUNTS[0].refreshToken;
    this.stableReset5h = new Date(Date.now() + 4 * 3600_000 + 15 * 60_000).toISOString();
    this.stableReset7d = new Date(Date.now() + 5 * 86400_000 + 2 * 3600_000).toISOString();
    for (const acc of DEFAULT_MOCK_ACCOUNTS) {
      this.registerAccount({ ...acc });
    }
  }

  public registerAccount(seed: MockGoogleAccountSeed): void {
    const copy = { ...seed };
    this.byRefresh.set(copy.refreshToken, copy);
  }

  public setNextOAuthLoginAccount(refreshToken: string): void {
    this.nextOAuthCodeRefreshToken = refreshToken;
  }

  public getRequestLog(): MockGoogleRequestRecord[] {
    return [...this.requestLog];
  }

  public clearRequestLog(): void {
    this.requestLog.length = 0;
  }

  public updateQuotaByEmail(
    email: string,
    patch: Partial<
      Pick<
        MockGoogleAccountSeed,
        | 'tier'
        | 'tierId'
        | 'emptyPaidTier'
        | 'gemini5h'
        | 'gemini7d'
        | 'claude5h'
        | 'claude7d'
        | 'validationBlocked'
        | 'loadCodeAssistIneligibleValidation'
        | 'validationUrl'
        | 'validationUrlMode'
        | 'validationLearnMoreUrl'
        | 'validationHelpLinks'
        | 'suspended'
        | 'appealUrl'
        | 'appealUrlMode'
        | 'appealHelpLinks'
        | 'genericForbidden'
        | 'revokedGrant'
        | 'tokenError'
        | 'loadCodeAssistStatus'
        | 'quotaSummaryDelayMs'
        | 'summaryStatus503'
        | 'totalOutage'
        | 'omitUserInfoEmail'
        | 'quotaDelayMs'
      >
    >,
  ): void {
    const lower = email.toLowerCase();
    for (const acc of this.byRefresh.values()) {
      if (acc.email.toLowerCase() === lower) {
        Object.assign(acc, patch);
      }
    }
  }

  /**
   * Simulates the user completing Google sign-in in their browser by following the
   * `302` redirect from `authUrl` back to `ag-switcher-core`'s loopback `127.0.0.1:<port>` listener.
   */
  public async completeLoopbackOAuthFromAuthUrl(authUrl: string): Promise<void> {
    const resp = await fetch(authUrl, { redirect: 'follow' });
    await resp.text().catch(() => '');
  }

  /**
   * Mints an OAuth authorization code without hitting `ag-switcher-core`'s loopback socket
   * directly, returning the full callback URL for Remote/SSH `'Paste Callback URL'` QuickInput tests.
   */
  public mintManualCallbackUrl(authUrl: string, overrideState?: string): string {
    const parsed = new URL(authUrl);
    const redirectUri = parsed.searchParams.get('redirect_uri') || 'http://127.0.0.1:9/oauth-callback';
    const state = overrideState ?? (parsed.searchParams.get('state') || '');
    const code = `mock_oauth_manual_code_${this.seq++}`;
    this.byAuthCode.set(code, this.nextOAuthCodeRefreshToken);
    return `${redirectUri}?code=${encodeURIComponent(code)}&state=${encodeURIComponent(state)}`;
  }

  public async start(): Promise<string> {
    if (this.server) {
      return this.baseUrl;
    }
    this.server = http.createServer((req, res) => {
      void this.handleRequest(req, res);
    });
    await new Promise<void>((resolve, reject) => {
      this.server!.listen(0, '127.0.0.1', () => {
        const addr = this.server!.address();
        this.port = typeof addr === 'object' && addr ? addr.port : 0;
        resolve();
      });
      this.server!.once('error', reject);
    });
    return this.baseUrl;
  }

  public async stop(): Promise<void> {
    if (!this.server) return;
    const srv = this.server;
    this.server = null;
    srv.closeAllConnections?.();
    await new Promise<void>((resolve) => srv.close(() => resolve()));
  }

  private async handleRequest(req: http.IncomingMessage, res: http.ServerResponse): Promise<void> {
    const reqUrl = new URL(req.url || '/', this.baseUrl);
    let rawBody = '';
    for await (const chunk of req) {
      rawBody += chunk.toString('utf8');
    }

    // 1. Interactive OAuth authorize endpoint -> auto-generates an auth code
    if (req.method === 'GET' && reqUrl.pathname === '/o/oauth2/v2/auth') {
      this.requestLog.push({
        method: 'GET',
        pathname: reqUrl.pathname,
        query: reqUrl.search,
      });
      const redirectUri = reqUrl.searchParams.get('redirect_uri') || '';
      const state = reqUrl.searchParams.get('state') || '';
      const code = `mock_oauth_code_${this.seq++}`;
      this.byAuthCode.set(code, this.nextOAuthCodeRefreshToken);
      if (redirectUri.startsWith('http://127.0.0.1:')) {
        const target = `${redirectUri}?code=${encodeURIComponent(code)}&state=${encodeURIComponent(state)}`;
        res.writeHead(302, { Location: target });
        res.end();
        return;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ code, state }));
      return;
    }

    // 2. Token exchange / refresh endpoint
    if (req.method === 'POST' && reqUrl.pathname === '/token') {
      const form = new URLSearchParams(rawBody);
      const grantType = form.get('grant_type');
      let refreshToken = form.get('refresh_token') || '';
      if (grantType === 'authorization_code') {
        const code = form.get('code') || '';
        refreshToken = this.byAuthCode.get(code) || '';
      }
      const acc = this.byRefresh.get(refreshToken);
      this.requestLog.push({
        method: 'POST',
        pathname: reqUrl.pathname,
        email: acc?.email,
        query: reqUrl.search,
      });
      if (acc && grantType === 'refresh_token' && acc.tokenError) {
        res.writeHead(acc.tokenError.status, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: acc.tokenError.error,
            error_description: acc.tokenError.description ?? 'OAuth token rejected.',
          }),
        );
        return;
      }
      if (!acc || (grantType === 'refresh_token' && acc.revokedGrant)) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: 'invalid_grant',
            error_description: 'Token has been expired or revoked.',
          }),
        );
        return;
      }

      // Completing an interactive authorization_code OAuth exchange heals a previously revoked grant
      if (grantType === 'authorization_code') {
        if (acc.revokedGrant) acc.revokedGrant = false;
        if (acc.tokenError) acc.tokenError = null;
      }

      const accessToken = `ya29.e2e_mock_access_${this.seq++}_${Buffer.from(acc.email).toString('hex').slice(0, 16)}`;
      this.byAccess.set(accessToken, acc);
      const jwtClaims: Record<string, unknown> = {
        name: acc.name,
        iat: Math.floor(Date.now() / 1000),
        exp: Math.floor(Date.now() / 1000) + 3600,
      };
      if (!acc.omitUserInfoEmail && acc.email) {
        jwtClaims.email = acc.email;
        jwtClaims.email_verified = true;
      }
      const idToken = makeUnsignedJwt(jwtClaims);

      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          access_token: accessToken,
          refresh_token: acc.refreshToken,
          expires_in: 3599,
          token_type: 'Bearer',
          id_token: idToken,
        }),
      );
      return;
    }

    // Resolve bearer token for authenticated endpoints
    const authHdr = req.headers.authorization || '';
    const bearer = authHdr.startsWith('Bearer ') ? authHdr.slice('Bearer '.length).trim() : '';
    const authedAcc =
      this.byAccess.get(bearer) ||
      [...this.byRefresh.values()].find((a) =>
        bearer.includes(Buffer.from(a.email).toString('hex').slice(0, 16)),
      );

    // 3. Google UserInfo endpoint
    if (req.method === 'GET' && reqUrl.pathname === '/oauth2/v2/userinfo') {
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      const userInfoBody: Record<string, unknown> = {
        name: authedAcc.name,
      };
      if (!authedAcc.omitUserInfoEmail && authedAcc.email) {
        userInfoBody.email = authedAcc.email;
        userInfoBody.verified_email = true;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(userInfoBody));
      return;
    }

    // 4. CloudCode loadCodeAssist
    if (req.method === 'POST' && reqUrl.pathname === '/v1internal:loadCodeAssist') {
      this.requestLog.push({
        method: 'POST',
        pathname: reqUrl.pathname,
        email: authedAcc?.email,
        query: reqUrl.search,
      });
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      if (authedAcc.loadCodeAssistStatus && authedAcc.loadCodeAssistStatus >= 400) {
        res.writeHead(authedAcc.loadCodeAssistStatus, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: {
              code: authedAcc.loadCodeAssistStatus,
              message: 'Cloud Code loadCodeAssist denied.',
              status: 'PERMISSION_DENIED',
            },
          }),
        );
        return;
      }
      if (authedAcc.loadCodeAssistIneligibleValidation) {
        const validationUrl =
          authedAcc.validationUrl === undefined
            ? `https://accounts.google.com/signin/continue?sarp=1&scc=1&continue=https%3A%2F%2Fdevelopers.google.com%2Fgemini-code-assist%2Fauth%2Fauth_success_gemini&plt=AKgnsbt%2B1%2F2%3D&email=${encodeURIComponent(authedAcc.email)}`
            : authedAcc.validationUrl;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            paidTier: authedAcc.emptyPaidTier
              ? {}
              : {
                  ...(authedAcc.tierId ? { id: authedAcc.tierId } : {}),
                  name: authedAcc.tier,
                },
            currentTier: null,
            ineligibleTiers: [
              {
                tierId: 'free-tier',
                reasonCode: 'VALIDATION_REQUIRED',
                reasonMessage: 'Verify your account to continue.',
                ...(validationUrl ? { validationUrl } : {}),
              },
            ],
          }),
        );
        return;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          cloudaicompanionProject: authedAcc.projectId,
          paidTier: authedAcc.emptyPaidTier
            ? {}
            : {
                ...(authedAcc.tierId ? { id: authedAcc.tierId } : {}),
                name: authedAcc.tier,
              },
          currentTier: {
            ...(authedAcc.tierId ? { id: authedAcc.tierId } : {}),
            name: authedAcc.tier,
          },
        }),
      );
      return;
    }

    // 5. CloudCode retrieveUserQuotaSummary
    if (req.method === 'POST' && reqUrl.pathname === '/v1internal:retrieveUserQuotaSummary') {
      this.requestLog.push({
        method: 'POST',
        pathname: reqUrl.pathname,
        email: authedAcc?.email,
        query: reqUrl.search,
      });
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      const summaryDelayMs = authedAcc.quotaSummaryDelayMs ?? authedAcc.quotaDelayMs ?? 0;
      if (summaryDelayMs > 0) {
        await new Promise((r) => setTimeout(r, summaryDelayMs));
      }
      if (authedAcc.totalOutage || authedAcc.summaryStatus503) {
        res.writeHead(503, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: {
              code: 503,
              message: 'The service is currently unavailable.',
              status: 'UNAVAILABLE',
            },
          }),
        );
        return;
      }
      if (authedAcc.validationBlocked) {
        const validationUrl =
          authedAcc.validationUrl === undefined
            ? `https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&email=${encodeURIComponent(authedAcc.email)}`
            : authedAcc.validationUrl;
        let details: Array<Record<string, unknown>>;
        if (authedAcc.validationUrlMode === 'omit') {
          details = [
            {
              '@type': 'type.googleapis.com/google.rpc.ErrorInfo',
              reason: 'VALIDATION_REQUIRED',
              domain: 'cloudcode-pa.googleapis.com',
            },
          ];
        } else if (authedAcc.validationUrlMode === 'help_links') {
          details = [
            {
              '@type': 'type.googleapis.com/google.rpc.ErrorInfo',
              reason: 'VALIDATION_REQUIRED',
              domain: 'cloudcode-pa.googleapis.com',
            },
            {
              '@type': 'type.googleapis.com/google.rpc.Help',
              links: [
                {
                  description: 'General policy overview',
                  url: 'https://support.google.com/cloud/answer/general-policy',
                },
                {
                  description: 'Verify your account',
                  url:
                    validationUrl ??
                    `https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&email=${encodeURIComponent(authedAcc.email)}`,
                },
              ],
            },
          ];
        } else if (authedAcc.validationUrlMode === 'learn_more') {
          details = [
            {
              '@type': 'type.googleapis.com/google.rpc.ErrorInfo',
              reason: 'VALIDATION_REQUIRED',
              domain: 'cloudcode-pa.googleapis.com',
              metadata: {
                validation_learn_more_url:
                  validationUrl ??
                  `https://accounts.google.com/signin/v2/challenge/selection?flowName=GlifWebSignIn&email=${encodeURIComponent(authedAcc.email)}`,
              },
            },
          ];
        } else {
          const metadata: Record<string, string> = {};
          if (validationUrl) {
            metadata.validation_url = validationUrl;
          }
          if (authedAcc.validationLearnMoreUrl) {
            metadata.validation_learn_more_url = authedAcc.validationLearnMoreUrl;
          }
          details = [
            {
              '@type': 'type.googleapis.com/google.rpc.ErrorInfo',
              reason: 'VALIDATION_REQUIRED',
              domain: 'cloudcode-pa.googleapis.com',
              metadata,
            },
          ];
          if (authedAcc.validationHelpLinks && authedAcc.validationHelpLinks.length > 0) {
            details.push({
              '@type': 'type.googleapis.com/google.rpc.Help',
              links: authedAcc.validationHelpLinks,
            });
          }
        }
        res.writeHead(403, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: {
              code: 403,
              message: 'Verify your account to continue using Gemini Code Assist.',
              status: 'PERMISSION_DENIED',
              details,
            },
          }),
        );
        return;
      }
      if (authedAcc.suspended) {
        const appealUrl =
          authedAcc.appealUrl === undefined
            ? `https://support.google.com/accounts/contact/disabled2?email=${encodeURIComponent(authedAcc.email)}`
            : authedAcc.appealUrl;
        const metadata: Record<string, string> = {};
        if (authedAcc.appealUrlMode !== 'omit' && appealUrl) {
          metadata.appeal_url = appealUrl;
        }
        const errorInfo: Record<string, unknown> = {
          '@type': 'type.googleapis.com/google.rpc.ErrorInfo',
          reason: 'TOS_VIOLATION',
          domain: 'cloudcode-pa.googleapis.com',
        };
        if (Object.keys(metadata).length > 0) {
          errorInfo.metadata = metadata;
        }
        const details: Array<Record<string, unknown>> = [errorInfo];
        if (authedAcc.appealHelpLinks && authedAcc.appealHelpLinks.length > 0) {
          details.push({
            '@type': 'type.googleapis.com/google.rpc.Help',
            links: authedAcc.appealHelpLinks,
          });
        }
        res.writeHead(403, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: {
              code: 403,
              message: 'Account has been disabled due to Terms of Service violation.',
              status: 'PERMISSION_DENIED',
              details,
            },
          }),
        );
        return;
      }
      if (authedAcc.genericForbidden) {
        res.writeHead(403, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: {
              code: 403,
              message: 'SUBSCRIPTION_REQUIRED: No active Code Assist entitlement on project.',
              status: 'PERMISSION_DENIED',
            },
          }),
        );
        return;
      }
      const future5h = this.stableReset5h;
      const future7d = this.stableReset7d;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          groups: [
            {
              displayName: 'Gemini',
              buckets: [
                { bucketId: 'gemini-5h', window: '5h', remainingFraction: authedAcc.gemini5h, resetTime: future5h },
                { bucketId: 'gemini-7d', window: '7d', remainingFraction: authedAcc.gemini7d, resetTime: future7d },
              ],
            },
            {
              displayName: 'Claude / 3P',
              buckets: [
                { bucketId: 'claude-5h', window: '5h', remainingFraction: authedAcc.claude5h, resetTime: future5h },
                { bucketId: 'claude-7d', window: '7d', remainingFraction: authedAcc.claude7d, resetTime: future7d },
              ],
            },
          ],
        }),
      );
      return;
    }

    // 6. CloudCode fetchAvailableModels fallback
    if (req.method === 'POST' && reqUrl.pathname === '/v1internal:fetchAvailableModels') {
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      if (authedAcc.totalOutage) {
        res.writeHead(503, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { code: 503, status: 'UNAVAILABLE' } }));
        return;
      }
      const future5h = this.stableReset5h;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          models: {
            'gemini-3.1-pro': {
              displayName: 'Gemini 3.1 Pro',
              quotaInfo: { remainingFraction: authedAcc.gemini5h, resetTime: future5h },
            },
            'claude-sonnet-4-6': {
              displayName: 'Claude Sonnet 4.6',
              quotaInfo: { remainingFraction: authedAcc.claude5h, resetTime: future5h },
            },
          },
        }),
      );
      return;
    }

    res.writeHead(404, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: `Unhandled mock Google route: ${req.method} ${reqUrl.pathname}` }));
  }
}
