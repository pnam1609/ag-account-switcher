import * as http from 'node:http';
import { URL, URLSearchParams } from 'node:url';

export interface MockGoogleAccountSeed {
  refreshToken: string;
  email: string;
  name: string;
  tier: string;
  projectId: string;
  gemini5h: number;
  gemini7d: number;
  claude5h: number;
  claude7d: number;
  validationBlocked?: boolean;
  suspended?: boolean;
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
  private nextOAuthCodeRefreshToken = DEFAULT_MOCK_ACCOUNTS[0].refreshToken;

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
    this.nextOAuthCodeRefreshToken = DEFAULT_MOCK_ACCOUNTS[0].refreshToken;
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

  public updateQuotaByEmail(
    email: string,
    patch: Partial<Pick<MockGoogleAccountSeed, 'gemini5h' | 'gemini7d' | 'claude5h' | 'claude7d' | 'validationBlocked' | 'suspended'>>,
  ): void {
    const lower = email.toLowerCase();
    for (const acc of this.byRefresh.values()) {
      if (acc.email.toLowerCase() === lower) {
        Object.assign(acc, patch);
      }
    }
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
      if (!acc) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            error: 'invalid_grant',
            error_description: 'Mock Google server rejected unknown or revoked refresh_token.',
          }),
        );
        return;
      }

      const accessToken = `ya29.e2e_mock_access_${this.seq++}_${Buffer.from(acc.email).toString('hex').slice(0, 16)}`;
      this.byAccess.set(accessToken, acc);
      const idToken = makeUnsignedJwt({
        email: acc.email,
        email_verified: true,
        name: acc.name,
        iat: Math.floor(Date.now() / 1000),
        exp: Math.floor(Date.now() / 1000) + 3600,
      });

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
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          email: authedAcc.email,
          name: authedAcc.name,
          verified_email: true,
        }),
      );
      return;
    }

    // 4. CloudCode loadCodeAssist
    if (req.method === 'POST' && reqUrl.pathname === '/v1internal:loadCodeAssist') {
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          cloudaicompanionProject: authedAcc.projectId,
          paidTier: { name: authedAcc.tier },
          currentTier: { name: authedAcc.tier },
        }),
      );
      return;
    }

    // 5. CloudCode retrieveUserQuotaSummary
    if (req.method === 'POST' && reqUrl.pathname === '/v1internal:retrieveUserQuotaSummary') {
      if (!authedAcc) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'unauthorized' }));
        return;
      }
      if (authedAcc.validationBlocked) {
        res.writeHead(403, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'VALIDATION_REQUIRED: Verify account' } }));
        return;
      }
      if (authedAcc.suspended) {
        res.writeHead(403, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'TOS_VIOLATION: Account suspended' } }));
        return;
      }
      const future5h = new Date(Date.now() + 4 * 3600_000 + 15 * 60_000).toISOString();
      const future7d = new Date(Date.now() + 5 * 86400_000 + 2 * 3600_000).toISOString();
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
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ models: [] }));
      return;
    }

    res.writeHead(404, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: `Unhandled mock Google route: ${req.method} ${reqUrl.pathname}` }));
  }
}
