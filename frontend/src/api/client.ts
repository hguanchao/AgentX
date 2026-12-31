import type { Provider } from '@/types'

export type AuthMode = 'apiKey' | 'subscription'
export type SubscriptionKind = 'claudeCode' | 'codex'
export type AccountStatus = 'active' | 'needsReauth' | 'rateLimited' | 'error'
export type ClientIdentity =
  | 'passthrough'
  | 'claude-code'
  | 'codex'
  | 'gemini-cli'
  | 'opencode'
  | 'pi'

export interface QuotaWindow {
  id: string
  label: string
  usedPercent: number
  resetsAtMs?: number
}

export interface AccountQuota {
  fetchedAtMs: number
  windows: QuotaWindow[]
  plan?: string
  creditsBalance?: string
}

export interface PublicAccount {
  id: string
  kind: SubscriptionKind
  label: string
  email: string | null
  plan: string | null
  enabled: boolean
  status: AccountStatus
  expiresAtMs: number
  lastError: string | null
  quota: AccountQuota | null
  createdAtMs: number
  updatedAtMs: number
}

export interface ModelSettings {
  contextWindow?: number | null
  maxOutput?: number | null
  priceInput?: number | null
  priceOutput?: number | null
  inputTypes: string[]
  capabilities: string[]
  reasoningEfforts: string[]
}

export interface PublicProvider extends Provider {
  baseUrls: Record<string, string>
  authMode: AuthMode
  subscriptionKind: SubscriptionKind | null
  hasApiKey: boolean
  apiKeyPreview: string | null
  apiKeyCount: number
  apiKeyPreviews: string[]
  accounts: PublicAccount[]
  modelNames: string[]
  modelMap: Record<string, string>
  modelSettings: Record<string, ModelSettings>
  headers: Record<string, string>
  extraBody: Record<string, unknown>
  clientIdentity: ClientIdentity
}

export interface LoginSession {
  sessionId: string
  providerId: string
  kind: SubscriptionKind
  state: 'waiting' | 'done' | 'failed' | 'canceled'
  verificationUrl: string | null
  userCode: string | null
  intervalSecs: number | null
  expiresAtMs: number
  account: PublicAccount | null
  error: string | null
  instructions: string
}

export interface HealthResponse {
  status: string
  version: string
  uptimeSecs: number
  providers: { total: number; enabled: number }
  gateway: { bind: string; port: number }
}

export interface AgentInfo {
  id: string
  name: string
  description: string
  detected: boolean
  connected: boolean
  configFiles: string[]
  baseUrl: string | null
  model: string | null
  backupAvailable: boolean
  error: string | null
}

export interface ProviderUsageItem {
  providerId: string
  requests: number
  successRequests: number
  promptTokens: number
  completionTokens: number
  totalTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  successDurationMs: number
}

export interface UsageTimelinePoint {
  startMs: number
  requests: number
  successRequests: number
  promptTokens: number
  completionTokens: number
  totalTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  successDurationMs: number
}

export interface UsageHeatmapDay {
  date: string
  timestampMs: number
  requests: number
  totalTokens: number
  future: boolean
}

export type UsageRange = '24h' | '7d' | '30d' | 'all'

export interface UsageSummary {
  totalRequests: number
  successRequests: number
  promptTokens: number
  completionTokens: number
  totalTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  avgDurationMs: number
  successDurationMs: number
  byProvider: ProviderUsageItem[]
  timeline: UsageTimelinePoint[]
  heatmap: UsageHeatmapDay[]
}

export interface UsageRequestsPage {
  total: number
  items: UsageRecord[]
}

export interface UsageRecord {
  timestampMs: number
  providerId: string
  model: string
  upstreamModel: string
  stream: boolean
  status: number
  durationMs: number
  promptTokens: number
  completionTokens: number
  totalTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  error?: string
  agent?: string
  account?: string
  firstTokenMs?: number
  security?: {
    masked: number
    warned: number
    blocked: number
    hits?: Array<{ kind: string; action: string; count: number }>
  }
}

export interface SessionUsage {
  promptTokens: number
  completionTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  totalTokens: number
  requests: number
}

export interface AgentSessionInfo {
  id: string
  agent: string
  agentLabel: string
  title: string
  cwd: string | null
  updatedAtMs: number
  models: string[]
  archived: boolean
  usage: SessionUsage
}

export interface SessionSourceInfo {
  id: string
  label: string
  available: boolean
  sessionCount: number
  totalTokens: number
}

export interface SessionsPayload {
  sources: SessionSourceInfo[]
  sessions: AgentSessionInfo[]
  scannedAtMs: number
}

export interface SessionMessage {
  role: 'user' | 'assistant'
  text: string
}

export interface SessionDetail {
  session: AgentSessionInfo
  messages: SessionMessage[]
  truncated: boolean
}

export interface SettingsPayload {
  bind: string
  port: number
  requestTimeoutSecs: number
  apiKey: string
  configPath: string
  dataDir: string
  runtimeBind?: string
  runtimePort?: number
  restartRequired?: boolean
}

export type CloseBehavior = 'tray' | 'quit'
export type ReduceMotionMode = 'system' | 'on' | 'off'
export type ProxyMode = 'system' | 'manual' | 'off'

export interface PreferencesPayload {
  closeBehavior: CloseBehavior
  startMinimized: boolean
  toastDurationMs: number
  stickyErrorToasts: boolean
  disabledSessionSources: string[]
  uiScale: number
  reduceMotion: ReduceMotionMode
  proxyMode: ProxyMode
  proxyUrl: string
}

export interface BackupExportResult {
  fileName: string
  path: string
  includesCredentials: boolean
}

export interface BackupImportResult {
  restartRequired: boolean
}

export type UpdatePreferencesInput = Partial<PreferencesPayload>

export type SecurityAction = 'mask' | 'warn' | 'block'

export interface SecurityRule {
  kind: string
  prefix: string
  regex: string
}

export interface SecurityConfig {
  enabled: boolean
  maskSecrets: boolean
  maskPersonal: boolean
  maskCode: boolean
  secretsAction: SecurityAction
  personalAction: SecurityAction
  codeAction: SecurityAction
  customWords: string[]
  wordsAnyCase: boolean
  wordsWhole: boolean
  customRules: SecurityRule[]
  allowlist: string[]
  skippedProviders: string[]
  codeMaxFiles: number
  codeMaxBytes: number
}

export interface SecurityHit {
  kind: string
  action: string
  count: number
}

export interface SecurityPreviewResult {
  output: string
  masked: number
  warned: number
  blocked: number
  hits: SecurityHit[]
}

export async function fetchSecurityConfig(): Promise<SecurityConfig> {
  return apiFetch<SecurityConfig>('/api/security')
}

export async function updateSecurityConfig(input: SecurityConfig): Promise<SecurityConfig> {
  return apiFetch<SecurityConfig>('/api/security', {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export async function previewSecurity(
  text: string,
  config: SecurityConfig,
): Promise<SecurityPreviewResult> {
  return apiFetch<SecurityPreviewResult>('/api/security/preview', {
    method: 'POST',
    body: JSON.stringify({ text, config }),
  })
}

export interface UpdateSettingsInput {
  bind?: string
  port?: number
  requestTimeoutSecs?: number
  apiKey?: string
}

export type PluginSource = 'npm' | 'github' | 'local'

export interface PluginInfo {
  spec: string
  name: string
  title: string
  shortName: string
  description: string | null
  version: string | null
  source: PluginSource
  enabled: boolean
  addedAtMs: number
  options: Record<string, unknown>
  optionsExample: Record<string, unknown> | null
  error: string | null
  /** 目前仅 `provider`（供应商接入） */
  kind: string
}

export interface PluginMarketItem {
  package: string
  name: string
  kind: string
  summary: string
  supported: boolean
  icon?: string | null
  users: number
  likes: number
  community: boolean
}

export interface PluginMarket {
  items: PluginMarketItem[]
  updatedAtMs: number | null
  error: string | null
}

export interface PluginsPayload {
  plugins: PluginInfo[]
  market: PluginMarket
}

interface ProviderBasePayload {
  id?: string
  name: string
  protocol: Provider['protocol']
  baseUrl: string
  baseUrls: Record<string, string>
  authMode?: AuthMode
  subscriptionKind?: SubscriptionKind | null
  models: string[]
  modelMap: Record<string, string>
  modelSettings: Record<string, ModelSettings>
  accent: string
  enabled: boolean
  headers: Record<string, string>
  extraBody: Record<string, unknown>
  clientIdentity: ClientIdentity
}

export interface CreateProviderInput extends ProviderBasePayload {
  authMode: AuthMode
  subscriptionKind: SubscriptionKind | null
  apiKeys: string[]
}

export interface UpdateProviderInput extends ProviderBasePayload {
  addApiKeys?: string[]
  removeApiKeys?: number[]
}

export interface ProbeProviderInput {
  id?: string
  protocol: Provider['protocol']
  baseUrl: string
  apiKey?: string
  headers?: Record<string, string>
  extraBody?: Record<string, unknown>
  clientIdentity?: ClientIdentity
}

export interface TestProviderModelInput extends ProbeProviderInput {
  model: string
}

export interface TestProviderModelResult {
  ok: boolean
  status: number | null
  model: string
  latencyMs: number
  error?: string
}

export interface DetectProviderInput {
  id?: string
  baseUrl: string
  apiKey?: string
  model?: string
  headers?: Record<string, string>
  extraBody?: Record<string, unknown>
  clientIdentity?: ClientIdentity
}

export interface DetectAttempt {
  protocol: Provider['protocol']
  ok: boolean
  latencyMs: number
  error?: string
}

export interface DetectProviderResult {
  detected: Provider['protocol'] | null
  model?: string
  results: DetectAttempt[]
}

let cachedBaseUrl: string | null = null

function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

/** Resolves the embedded gateway base URL exposed by the Tauri desktop shell. */
async function resolveBaseUrl(): Promise<string> {
  if (cachedBaseUrl !== null) return cachedBaseUrl
  if (!isTauri()) {
    throw new Error('AntX 控制台仅支持桌面应用，请通过 pnpm desktop dev 启动')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  cachedBaseUrl = await invoke<string>('gateway_base_url')
  return cachedBaseUrl
}

/** Gateway base URL if it has already been resolved. */
export function cachedGatewayBaseUrl(): string | null {
  return cachedBaseUrl
}

/** Resolves the embedded gateway base URL (for media URLs such as provider icons). */
export function resolveGatewayBaseUrl(): Promise<string> {
  return resolveBaseUrl()
}

async function apiFetch<T>(path: string, init?: RequestInit, timeoutMs = 10_000): Promise<T> {
  const base = await resolveBaseUrl()
  const response = await fetch(`${base}${path}`, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...init?.headers,
    },
    signal: AbortSignal.timeout(timeoutMs),
  })

  if (!response.ok) {
    const text = await response.text()
    let message = `HTTP ${response.status}`
    try {
      const parsed = JSON.parse(text) as { error?: string }
      if (parsed.error) message = parsed.error
    } catch {
      if (text) message = text
    }
    throw new Error(message)
  }

  if (response.status === 204) return undefined as T
  return (await response.json()) as T
}

export function fetchHealth(): Promise<HealthResponse> {
  return apiFetch<HealthResponse>('/api/health')
}

export function fetchProviders(): Promise<PublicProvider[]> {
  return apiFetch<PublicProvider[]>('/api/providers')
}

export function fetchAgents(): Promise<AgentInfo[]> {
  return apiFetch<AgentInfo[]>('/api/agents')
}

export function connectAgent(id: string, model: string): Promise<AgentInfo> {
  return apiFetch<AgentInfo>(`/api/agents/${encodeURIComponent(id)}/connect`, {
    method: 'POST',
    body: JSON.stringify({ model }),
  })
}

export function setAgentModel(id: string, model: string): Promise<AgentInfo> {
  return apiFetch<AgentInfo>(`/api/agents/${encodeURIComponent(id)}/model`, {
    method: 'POST',
    body: JSON.stringify({ model }),
  })
}

export function disconnectAgent(id: string): Promise<AgentInfo> {
  return apiFetch<AgentInfo>(`/api/agents/${encodeURIComponent(id)}/disconnect`, {
    method: 'POST',
  })
}

export function setProviderEnabled(id: string, enabled: boolean): Promise<PublicProvider> {
  return apiFetch<PublicProvider>(`/api/providers/${encodeURIComponent(id)}/enabled`, {
    method: 'PATCH',
    body: JSON.stringify({ enabled }),
  })
}

export function createProvider(input: CreateProviderInput): Promise<PublicProvider> {
  return apiFetch<PublicProvider>('/api/providers', {
    method: 'POST',
    body: JSON.stringify(input),
  })
}

export function updateProvider(id: string, input: UpdateProviderInput): Promise<PublicProvider> {
  return apiFetch<PublicProvider>(`/api/providers/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function deleteProvider(id: string): Promise<void> {
  return apiFetch<void>(`/api/providers/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  })
}

export function fetchProviderModels(input: ProbeProviderInput): Promise<{ models: string[] }> {
  return apiFetch<{ models: string[] }>(
    '/api/providers/models',
    { method: 'POST', body: JSON.stringify(input) },
    25_000,
  )
}

export function testProviderModel(input: TestProviderModelInput): Promise<TestProviderModelResult> {
  return apiFetch<TestProviderModelResult>(
    '/api/providers/test',
    { method: 'POST', body: JSON.stringify(input) },
    35_000,
  )
}

export function detectProvider(input: DetectProviderInput): Promise<DetectProviderResult> {
  return apiFetch<DetectProviderResult>(
    '/api/providers/detect',
    { method: 'POST', body: JSON.stringify(input) },
    80_000,
  )
}

export function fetchUsage(range: UsageRange = '24h'): Promise<UsageSummary> {
  const tzOffsetMinutes = -new Date().getTimezoneOffset()
  const params = new URLSearchParams({
    range,
    tzOffsetMinutes: String(tzOffsetMinutes),
  })
  return apiFetch<UsageSummary>(`/api/usage?${params.toString()}`)
}

export function fetchUsageRequests(
  range: UsageRange,
  limit = 50,
  offset = 0,
): Promise<UsageRequestsPage> {
  const tzOffsetMinutes = -new Date().getTimezoneOffset()
  const params = new URLSearchParams({
    range,
    tzOffsetMinutes: String(tzOffsetMinutes),
    limit: String(limit),
    offset: String(offset),
  })
  return apiFetch<UsageRequestsPage>(`/api/usage/requests?${params.toString()}`)
}

export function fetchSessions(): Promise<SessionsPayload> {
  return apiFetch<SessionsPayload>('/api/sessions', undefined, 30_000)
}

export function fetchSessionDetail(agent: string, id: string): Promise<SessionDetail> {
  return apiFetch<SessionDetail>(
    `/api/sessions/${encodeURIComponent(agent)}/${encodeURIComponent(id)}`,
    undefined,
    30_000,
  )
}

export function clearUsage(): Promise<void> {
  return apiFetch<void>('/api/usage', { method: 'DELETE' })
}

export function fetchPreferences(): Promise<PreferencesPayload> {
  return apiFetch<PreferencesPayload>('/api/preferences')
}

export function updatePreferences(input: UpdatePreferencesInput): Promise<PreferencesPayload> {
  return apiFetch<PreferencesPayload>('/api/preferences', {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function exportConfigBackup(): Promise<BackupExportResult> {
  return apiFetch<BackupExportResult>('/api/backup/export', { method: 'POST' }, 30_000)
}

export function importConfigBackup(backup: unknown): Promise<BackupImportResult> {
  return apiFetch<BackupImportResult>(
    '/api/backup/import',
    { method: 'POST', body: JSON.stringify(backup) },
    30_000,
  )
}

export async function openDirectory(kind: 'config' | 'data'): Promise<void> {
  if (!isTauri()) {
    throw new Error('仅支持桌面应用')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('open_directory', { kind })
}

export function fetchSettings(): Promise<SettingsPayload> {
  return apiFetch<SettingsPayload>('/api/settings')
}

export function updateSettings(input: UpdateSettingsInput): Promise<SettingsPayload> {
  return apiFetch<SettingsPayload>('/api/settings', {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function startAccountLogin(
  providerId: string,
  input: { accountId?: string } = {},
): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/login`,
    { method: 'POST', body: JSON.stringify(input) },
    35_000,
  )
}

export function getAccountLogin(
  providerId: string,
  sessionId: string,
): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/login/${encodeURIComponent(sessionId)}`,
  )
}

export function completeAccountLogin(
  providerId: string,
  sessionId: string,
  code: string,
): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/login/${encodeURIComponent(sessionId)}/complete`,
    { method: 'POST', body: JSON.stringify({ code }) },
    30_000,
  )
}

export function cancelAccountLogin(
  providerId: string,
  sessionId: string,
): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/login/${encodeURIComponent(sessionId)}/cancel`,
    { method: 'POST' },
  )
}

export function startSubscriptionLogin(kind: SubscriptionKind): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    '/api/subscription/login',
    { method: 'POST', body: JSON.stringify({ kind }) },
    35_000,
  )
}

export function getSubscriptionLogin(sessionId: string): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/subscription/login/${encodeURIComponent(sessionId)}`,
  )
}

export function completeSubscriptionLogin(
  sessionId: string,
  code: string,
): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/subscription/login/${encodeURIComponent(sessionId)}/complete`,
    { method: 'POST', body: JSON.stringify({ code }) },
    30_000,
  )
}

export function cancelSubscriptionLogin(sessionId: string): Promise<LoginSession> {
  return apiFetch<LoginSession>(
    `/api/subscription/login/${encodeURIComponent(sessionId)}/cancel`,
    { method: 'POST' },
  )
}

export function setAccountEnabled(
  providerId: string,
  accountId: string,
  enabled: boolean,
): Promise<PublicProvider> {
  return apiFetch<PublicProvider>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/${encodeURIComponent(accountId)}/enabled`,
    { method: 'PATCH', body: JSON.stringify({ enabled }) },
  )
}

export function refreshAccountQuota(
  providerId: string,
  accountId: string,
): Promise<PublicAccount> {
  return apiFetch<PublicAccount>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/${encodeURIComponent(accountId)}/quota`,
    { method: 'POST' },
    30_000,
  )
}

export function deleteAccount(providerId: string, accountId: string): Promise<void> {
  return apiFetch<void>(
    `/api/providers/${encodeURIComponent(providerId)}/accounts/${encodeURIComponent(accountId)}`,
    { method: 'DELETE' },
  )
}

export function fetchPlugins(): Promise<PluginsPayload> {
  return apiFetch<PluginsPayload>('/api/plugins', undefined, 15_000)
}

export function refreshPluginsMarket(): Promise<PluginMarket> {
  return apiFetch<PluginMarket>('/api/plugins/market/refresh', { method: 'POST' }, 60_000)
}

export function installPlugin(spec: string): Promise<PluginInfo> {
  return apiFetch<PluginInfo>(
    '/api/plugins/install',
    { method: 'POST', body: JSON.stringify({ spec }) },
    120_000,
  )
}

export function setPluginEnabled(spec: string, enabled: boolean): Promise<PluginInfo> {
  return apiFetch<PluginInfo>('/api/plugins/enabled', {
    method: 'POST',
    body: JSON.stringify({ spec, enabled }),
  })
}

export function setPluginOptions(
  spec: string,
  options: Record<string, unknown> | null,
): Promise<PluginInfo> {
  return apiFetch<PluginInfo>('/api/plugins/options', {
    method: 'PUT',
    body: JSON.stringify({ spec, options }),
  })
}

export function uninstallPlugin(spec: string): Promise<void> {
  return apiFetch<void>(`/api/plugins?spec=${encodeURIComponent(spec)}`, {
    method: 'DELETE',
  })
}

export interface PluginProviderMethod {
  index: number
  type: 'oauth' | 'api' | string
  label: string
  placeholder: string
  keyless: boolean
  keyAsked: boolean
}

export interface PluginProviderCheckinRecord {
  provider: string
  account: string
  day: string
  /** `claimed` | `done` | `ineligible` | `inactive` | `captcha` | `action_required` | `failed` */
  outcome: string
  credit: number
  streak: number
  message: string
  until: string
  checkedAt: number
}

export interface PluginProviderOption {
  key: string
  label: string
  description: string
  default: boolean
  value: boolean
  confirm: string
  filtersModels: boolean
  placement: string
}

export interface PluginProviderAccountLapse {
  since: number
  source: string
  message?: string
}

export interface PluginProviderAccount {
  key: string
  type: string
  accountId: string
  plan: string
  hint: string
  label: string
  models: string[]
  checkinRecord?: PluginProviderCheckinRecord | null
  lapsed?: PluginProviderAccountLapse | null
}

export interface PluginProviderModelSettings {
  contextWindow?: number | null
  maxOutput?: number | null
  priceInput?: number | null
  priceOutput?: number | null
  inputTypes?: string[]
  capabilities?: string[]
  reasoningEfforts?: string[]
}

export interface PluginProviderModel {
  id: string
  name: string
  npm: string
  url: string
  apiId: string
  context: number
  output: number
  reasoning: boolean
  image: boolean
  inputs: string[]
  variants: string[]
  selected?: boolean
  free?: boolean
  rate?: number
  tag?: string
  /** `anthropic` / `chat` / `responses`，空字符串表示暂不支持转发 */
  protocol: string
}

export interface PluginProviderInfo {
  id: string
  spec: string
  name: string
  npm: string
  api: string
  icon: string
  website: string
  keysUrl: string
  signedIn: boolean
  usage: boolean
  checkin: boolean
  autoCheckin?: boolean
  options?: PluginProviderOption[]
  methods: PluginProviderMethod[]
  accounts: PluginProviderAccount[]
  models: PluginProviderModel[]
  modelSettings?: Record<string, PluginProviderModelSettings>
  listError: string
}

export interface PluginProviderUsageWindow {
  name: string
  used: number | null
  resetsAt: string
  startsAt: string
  resetSecs: number
  display: string
  amount: number
  limit: number
  unit: string
  span: number
  model: string
  models: string[]
  notModels: string[]
  family: string
  pool: string
  aside: boolean
  runsOutAt: string
  runsOut: number
  outlasts: number
  credits: boolean
  free: boolean
  balance: number | null
  balanceText: string
  marker: number | null
}

export interface PluginProviderUsage {
  notRead?: boolean
  kind?: string
  plan?: string
  until?: string
  renew?: string
  balance?: string
  error?: string
  user?: string
  signIn?: string
  windows?: PluginProviderUsageWindow[]
  actions?: unknown[]
}

export interface PluginProviderLoadError {
  spec: string
  error: string
}

export interface PluginProvidersCatalog {
  /** `unloaded` | `starting` | `ready` | `error` */
  state: string
  error: string | null
  runtime: string | null
  providers: PluginProviderInfo[]
  loadErrors: PluginProviderLoadError[]
}

export interface PluginSignInAuthorize {
  session: string
  /** `code`（粘贴授权码）或 `auto`（浏览器完成后自动收尾） */
  flow: string
  url: string
  instructions: string
  opened: boolean
  parallel: boolean
}

export interface PluginSignInStatus {
  session: string
  /** `waiting` | `ok` | `error` | `cancelled` | `unknown` */
  status: string
  error: string | null
}

export interface PluginPromptOption {
  label: string
  value: string
  hint?: string
}

export interface PluginPromptField {
  type: string
  key: string
  message: string
  placeholder?: string
  options?: PluginPromptOption[]
}

export function fetchPluginProviders(): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>('/api/plugin-providers', undefined, 20_000)
}

export function refreshPluginProviders(provider?: string): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/refresh',
    { method: 'POST', body: JSON.stringify(provider ? { provider } : {}) },
    120_000,
  )
}

export function updatePluginProviderOptions(
  provider: string,
  values: Record<string, boolean>,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/options',
    { method: 'POST', body: JSON.stringify({ provider, values }) },
    120_000,
  )
}

export function updatePluginProviderModels(
  provider: string,
  models: string[],
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/models',
    { method: 'POST', body: JSON.stringify({ provider, models }) },
    30_000,
  )
}

export function updatePluginProviderModelSettings(
  provider: string,
  model: string,
  settings: PluginProviderModelSettings | null,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/model-settings',
    { method: 'POST', body: JSON.stringify({ provider, model, settings }) },
    30_000,
  )
}

export function setPluginProviderAutoCheckin(
  provider: string,
  enabled: boolean,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/auto-checkin',
    { method: 'POST', body: JSON.stringify({ provider, enabled }) },
    30_000,
  )
}

export function fetchPluginProviderUsage(
  provider: string,
  account: string,
): Promise<PluginProviderUsage> {
  const params = new URLSearchParams({ provider })
  if (account) params.set('account', account)
  return apiFetch<PluginProviderUsage>(
    `/api/plugin-providers/usage?${params.toString()}`,
    undefined,
    60_000,
  )
}

export function checkinPluginProvider(
  provider: string,
  accountKey?: string,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/checkin',
    { method: 'POST', body: JSON.stringify({ provider, accountKey: accountKey ?? null }) },
    120_000,
  )
}

export function signOutPluginProvider(
  provider: string,
  accountKey: string,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/signout',
    { method: 'POST', body: JSON.stringify({ provider, accountKey }) },
    120_000,
  )
}

export function promptPluginSignIn(
  provider: string,
  method: number,
  inputs: Record<string, string>,
): Promise<{ prompt: PluginPromptField | null }> {
  return apiFetch<{ prompt: PluginPromptField | null }>('/api/plugin-providers/signin/prompt', {
    method: 'POST',
    body: JSON.stringify({ provider, method, inputs }),
  })
}

export function validatePluginSignIn(
  provider: string,
  method: number,
  key: string,
  value: string,
): Promise<{ error: string | null }> {
  return apiFetch<{ error: string | null }>('/api/plugin-providers/signin/validate', {
    method: 'POST',
    body: JSON.stringify({ provider, method, key, value }),
  })
}

export function startPluginSignIn(
  provider: string,
  method: number,
  inputs: Record<string, string>,
  again?: string,
): Promise<PluginSignInAuthorize> {
  return apiFetch<PluginSignInAuthorize>(
    '/api/plugin-providers/signin/start',
    { method: 'POST', body: JSON.stringify({ provider, method, inputs, again }) },
    90_000,
  )
}

export function completePluginSignIn(
  session: string,
  code: string,
  provider: string,
): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>(
    '/api/plugin-providers/signin/complete',
    { method: 'POST', body: JSON.stringify({ session, code, provider }) },
    120_000,
  )
}

export function pluginSignInStatus(session: string): Promise<PluginSignInStatus> {
  return apiFetch<PluginSignInStatus>(
    `/api/plugin-providers/signin/status?session=${encodeURIComponent(session)}`,
  )
}

export function submitPluginApiKey(
  provider: string,
  method: number,
  inputs: Record<string, string>,
  key: string,
  again?: string,
): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>(
    '/api/plugin-providers/signin/api-key',
    { method: 'POST', body: JSON.stringify({ provider, method, inputs, key, again }) },
    120_000,
  )
}

export function cancelPluginSignIn(session: string): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/plugin-providers/signin/cancel', {
    method: 'POST',
    body: JSON.stringify({ session }),
  })
}