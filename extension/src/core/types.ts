/**
 * Shared TypeScript contracts for the Extension Host, Webview messaging bridge,
 * live Hub telemetry snapshots, and Rust sidecar JSON IPC.
 */

// ---------------------------------------------------------------------------
// Primitive Enumerations & Shared Sub-Structures
// ---------------------------------------------------------------------------

export type TransportProtocol = 'http' | 'https';
export type ActivityRange = 'all' | '30d' | '7d' | '24h';
export type AutoSwitchPoolMode = 'claude' | 'gemini' | 'any';
export type ThreadProtectionMode = 'force' | 'safe';
export type ModelFamily = 'other' | 'claude' | 'gemini';
export type SidebarTabId = 'activity' | 'accounts';
export type QuotaWindowKind = 'weekly' | '5h' | string;

export type SwitchOutcomeMode =
  | 'synced'
  | 'skipped'
  | 'credentials_only'
  | 'restarted'
  | 'hot_switch'
  | 'suppressed'
  | 'hub_restarted'
  | 'deferred_active_thread'
  | 'hot_switch_in_place'
  | string;

export interface TokenVolumeBreakdown {
  cacheTokens: number;
  outputTokens: number;
  inputTokens: number;
  tokens: number;
}

// ---------------------------------------------------------------------------
// Webview Messaging Contract & Snapshot View Models
// ---------------------------------------------------------------------------

export interface AutoSwitchConfigView {
  threadMode: ThreadProtectionMode;
  pool: AutoSwitchPoolMode;
  threshold: number;
  enabled: boolean;
}

export interface DeferredSwitchView {
  queuedAtMs: number;
  activeCascades: Array<RunningCascadeInfo>;
  email: string;
  accountId: string;
}

export interface SidebarSnapshot {
  errorBanner: string | null;
  lastUpdatedMs: number | null;
  pollIntervalMs: number;
  activity: ActivitySummaryView | null;
  cleanRestartOnSwitch: boolean;
  deferredSwitch: DeferredSwitchView | null;
  autoSwitch: AutoSwitchConfigView;
  accountCards: Array<AccountCard>;
  activeTab?: SidebarTabId;
}

export type ExtensionToWebviewMessage =
  | { message: string | null; type: 'error' }
  | { loading: boolean; type: 'loading' }
  | { snapshot: SidebarSnapshot; type: 'snapshot' };

export type WebviewToExtensionMessage =
  | { accountId: string; type: 'removeAccount' }
  | { ms: number; type: 'setPollInterval' }
  | { type: 'openActivityExplorer' }
  | { range: ActivityRange; type: 'setActivityRange' }
  | { accountId: string; type: 'attachToken' }
  | { accountId: string; type: 'copyAccountToken' }
  | { patch: Partial<AutoSwitchConfigView>; type: 'updateAutoSwitch' }
  | { type: 'toggleCleanRestart' }
  | { accountId: string; type: 'reauthAccount' }
  | { type: 'cancelDeferredSwitch' }
  | { accountId: string; type: 'switchAccount' }
  | { type: 'forceDeferredSwitch' }
  | { type: 'addAccountByToken' }
  | { type: 'addAccount' }
  | { type: 'captureCurrent' }
  | { type: 'refresh' }
  | { type: 'ready' };

// ---------------------------------------------------------------------------
// Activity & Cost Analytics View Models
// ---------------------------------------------------------------------------

export interface ConversationCatalogItem {
  mtime_ms: number;
  title?: string;
  id: string;
}

export interface ConversationCatalogResponse {
  items: Array<ConversationCatalogItem>;
}

export interface CopyTokenResponse {
  channel: string;
  copied: boolean;
  email: string;
  account_id: string;
}

export interface ActivityBucketPoint extends TokenVolumeBreakdown {
  isCurrent?: boolean;
  turns: number;
  costUsd: number;
  fullLabel: string;
  label: string;
}

export interface ActivityModelShare extends TokenVolumeBreakdown {
  turns: number;
  costUsd: number;
  percentage: number;
  displayName: string;
  family: ModelFamily;
}

export interface ActivityThreadItem {
  primaryModel: string;
  turns: number;
  costUsd: number;
  tokens: number;
  updatedAtMs: number;
  title: string;
  id: string;
}

export interface ActivitySummaryView {
  error?: string | null;
  scanning?: boolean;
  recentThreads: Array<ActivityThreadItem>;
  models: Array<ActivityModelShare>;
  buckets: Array<ActivityBucketPoint>;
  activeThreads: number;
  apiTurns: number;
  cacheHitPct: number;
  cacheSavedUsd: number;
  estimatedCostUsd: number;
  reasoningTokens: number;
  cacheTokens: number;
  outputTokens: number;
  inputTokens: number;
  totalTokens: number;
  dateLabel: string;
  range: ActivityRange;
}

// ---------------------------------------------------------------------------
// Live Hub Telemetry & Account Card Presentation Models
// ---------------------------------------------------------------------------

export interface ServerInfo {
  httpsPort?: number;
  protocol: TransportProtocol;
  csrfToken: string;
  port: number;
}

export interface ModelQuotaInfo {
  resetTime?: string;
  remainingFraction?: number;
}

export interface ModelOrAliasRef {
  model?: string;
}

export interface ClientModelConfig {
  quotaInfo?: ModelQuotaInfo;
  modelOrAlias?: ModelOrAliasRef;
  modelId?: string;
  label?: string;
}

export interface HubCascadeModelConfigData {
  clientModelConfigs?: Array<ClientModelConfig>;
}

export interface HubCreditBalance {
  creditAmount?: string;
  creditType: string;
}

export interface HubUserTierPayload {
  availableCredits?: Array<HubCreditBalance>;
  name?: string;
  id?: string;
}

export interface HubPlanLimits {
  monthlyFlowCredits?: number;
  monthlyPromptCredits?: number;
}

export interface HubPlanStatusPayload {
  planInfo?: HubPlanLimits;
  availableFlowCredits?: number;
  availablePromptCredits?: number;
}

export interface HubUserStatusPayload {
  planStatus?: HubPlanStatusPayload;
  userTier?: HubUserTierPayload;
  cascadeModelConfigData?: HubCascadeModelConfigData;
  name?: string;
  email?: string;
}

export interface LocalQuotaData {
  userStatus?: HubUserStatusPayload;
}

export interface QuotaWindowBucket {
  description?: string;
  resetTime: string;
  percentage: number;
  window: QuotaWindowKind;
  bucketId: string;
}

export interface QuotaSummaryGroup {
  weekly?: QuotaWindowBucket;
  fiveHour?: QuotaWindowBucket;
  description?: string;
  shortName: string;
  name: string;
}

export interface AccountCreditMetrics {
  flowCreditsMax: number | null;
  promptCreditsMax: number | null;
  flowCredits: number | null;
  promptCredits: number | null;
  aiCredits: number | null;
  tierId?: string | null;
  tierName: string | null;
}

export interface AccountLifecycleFlags {
  isDeferredTarget?: boolean;
  isPendingTarget?: boolean;
  isTransitioning?: boolean;
  isUntracked?: boolean;
  validationBlocked?: boolean;
  banned?: boolean;
  isLocal: boolean;
  isError: boolean;
  isActive: boolean;
}

export interface AccountCard extends AccountCreditMetrics, AccountLifecycleFlags {
  dataTimestamp?: number;
  pendingEmail?: string;
  errorMessage?: string;
  resetTime: string;
  quotaGroups?: Array<QuotaSummaryGroup>;
  trackingId?: string;
  name?: string;
  email: string;
  id: string;
}

// ---------------------------------------------------------------------------
// Rust Sidecar IPC Envelopes & Core Domain DTOs
// ---------------------------------------------------------------------------

export interface ErrorPayload {
  message: string;
  code: string;
}

export interface ResponseEnvelope<T> {
  error?: ErrorPayload;
  data?: T;
  ok: boolean;
}

export interface PingResponse {
  account_count: number;
  vault_dir: string;
  arch: string;
  os: string;
  version: string;
}

export interface ClientRuntimeStatus {
  suppressed?: boolean;
  version?: string;
  token_fingerprint?: string;
  active_email?: string;
  active_account_id?: string;
  running: boolean;
}

export interface ActiveClientsStatus {
  agy: ClientRuntimeStatus;
  classic: ClientRuntimeStatus;
  ide: ClientRuntimeStatus;
}

export interface QuotaBucket {
  display_name?: string;
  reset_time: string;
  remaining_fraction: number;
  window: string;
  bucket_id: string;
}

export interface QuotaGroup {
  buckets: Array<QuotaBucket>;
  display_name: string;
}

export interface QuotaView {
  groups: Array<QuotaGroup>;
  is_forbidden: boolean;
  last_updated: number;
  subscription_tier?: string | null;
  gemini_pct?: number | null;
  claude_pct?: number | null;
}

export interface AccountView {
  last_used: number;
  quota?: QuotaView;
  active_on: Array<string>;
  validation_blocked: boolean;
  banned: boolean;
  disabled: boolean;
  has_device_profile: boolean;
  channels: Array<string>;
  name?: string;
  email: string;
  id: string;
}

export interface ListResponse {
  clients: ActiveClientsStatus;
  accounts: Array<AccountView>;
}

export interface RunningCascadeInfo {
  hub_pid: number;
  status: string;
  summary: string;
  cascade_id: string;
}

export interface HubInfo {
  running_cascades: number;
  active_email?: string;
  workspace_dir?: string;
  ls_version?: string;
  csrf_token: string;
  protocol: TransportProtocol;
  https_port?: number;
  port: number;
  ppid?: number;
  pid: number;
}

export interface HubStatusResponse {
  primary_user_status?: LocalQuotaData | null;
  running_cascades: Array<RunningCascadeInfo>;
  hubs: Array<HubInfo>;
}

export interface FallbackRecommendation {
  reason: string;
  candidate_pct?: number;
  candidate_email?: string;
  candidate_id?: string;
  active_pct?: number;
  should_switch: boolean;
}

export interface ClientSwitchOutcome {
  detail: string;
  mode: SwitchOutcomeMode;
  target: string;
}

export interface SwitchResponse {
  outcomes: Array<ClientSwitchOutcome>;
  active_cascades?: Array<RunningCascadeInfo>;
  deferred?: boolean;
  email: string;
  account_id: string;
}

export interface PrepareRelaunchResponse {
  armed: boolean;
  peer_host_count?: number;
  exe_path: string;
  host_kind: string;
  host_root_pid: number;
  email: string;
  account_id: string;
}

export interface RelaunchInterruptItem {
  kind: string;
  label: string;
  host_kind: string;
  host_label: string;
  pid: number;
}

export interface InspectRelaunchInterruptsResponse {
  host_count: number;
  peer_host_count: number;
  items: Array<RelaunchInterruptItem>;
}

export interface OAuthAuthUrlEvent {
  channel: string;
  state: string;
  redirect_uri: string;
  auth_url: string;
  event: 'auth_url';
}

export interface OAuthLoginResult {
  account: AccountView;
  created: boolean;
}

export interface CapturedEntry {
  created: boolean;
  channel: string;
  source: string;
  email: string;
  account_id: string;
}

export interface CaptureSummary {
  warnings: Array<string>;
  captured: Array<CapturedEntry>;
}

export interface QuotaRefreshItem {
  error?: string;
  subscription_tier?: string;
  gemini_pct?: number;
  claude_pct?: number;
  ok: boolean;
  email: string;
  account_id: string;
}

export interface QuotaRefreshReport {
  results: Array<QuotaRefreshItem>;
}

export interface ImportSummary {
  warnings: Array<string>;
  skipped: number;
  merged: number;
  imported: number;
}
