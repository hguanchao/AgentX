import type { Provider, Protocol } from '@/types'
import { apiFetch, isTauri } from './http'

export { cachedGatewayBaseUrl, resolveGatewayBaseUrl } from './http'
export * from './pluginProviders'

export type AuthMode = 'apiKey' | 'subscription'
export type SubscriptionKind = 'claudeCode' | 'codex'
export type AccountStatus = 'active' | 'needsReauth' | 'rateLimited' | 'error'
export type ClientIdentity =
  | 'passthrough'
  | 'claude-code'
  | 'codex'
  | 'antigravity'
  | 'opencode'
  | 'pi'
  | 'zcode'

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
  protocol?: Protocol | null
  contextWindow?: number | null
  maxOutput?: number | null
  priceInput?: number | null
  priceOutput?: number | null
  inputTypes: string[]
  capabilities: string[]
  reasoningEfforts: string[]
  /** 模型级客户端标识覆盖；为空时跟随供应商配置。 */
  clientIdentity?: ClientIdentity | null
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
  availableModels: string[]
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

export type ProviderBalanceSource = 'new-api' | 'sub2api'

export interface ProviderBalance {
  amountUsd: number
  source: ProviderBalanceSource
  updatedAtMs: number
}

export interface ProviderBalancesResponse {
  balances: Record<string, ProviderBalance>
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
  mcpInstalled: boolean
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
  securityMasked: number
  securityWarned: number
  securityBlocked: number
  byProvider: ProviderUsageItem[]
  timeline: UsageTimelinePoint[]
  heatmap: UsageHeatmapDay[]
}

export type UsageRequestSecurityFilter = 'all' | 'hit' | 'masked' | 'warned' | 'blocked'

export interface UsageRequestsPage {
  total: number
  items: UsageRecord[]
}

export interface UsageRecord {
  timestampMs: number
  /** 请求类型：chat / vision / image / video / speech / search；旧记录按 chat 展示。 */
  kind?: string
  /** 调用方入站协议；旧记录无此字段。 */
  inboundProtocol?: string
  /** 实际发往上游的协议；与入站协议不同表示自动转换了协议。 */
  upstreamProtocol?: string
  /** 排查信息查询 ID（旧记录为空）。 */
  requestId?: string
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
  /** 请求指定的推理强度；旧记录无此字段。 */
  reasoningEffort?: string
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

export async function fetchSecurityConfig(): Promise<SecurityConfig> {
  return apiFetch<SecurityConfig>('/api/security')
}

export async function updateSecurityConfig(input: SecurityConfig): Promise<SecurityConfig> {
  return apiFetch<SecurityConfig>('/api/security', {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export interface UpdateSettingsInput {
  bind?: string
  port?: number
  requestTimeoutSecs?: number
  apiKey?: string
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
  availableModels: string[]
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
  updateApiKeys?: ProviderKeyUpdate[]
}

export interface ProviderKeyUpdate {
  index: number
  key: string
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

export function fetchHealth(): Promise<HealthResponse> {
  return apiFetch<HealthResponse>('/api/health')
}

export function fetchProviders(): Promise<PublicProvider[]> {
  return apiFetch<PublicProvider[]>('/api/providers')
}

export function fetchProviderBalances(): Promise<ProviderBalancesResponse> {
  return apiFetch<ProviderBalancesResponse>('/api/providers/balances', undefined, 20_000)
}

export function fetchProviderKey(id: string, index: number): Promise<{ key: string }> {
  return apiFetch<{ key: string }>(
    `/api/providers/${encodeURIComponent(id)}/keys/${index}`,
  )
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

export function reorderProviders(ids: string[]): Promise<PublicProvider[]> {
  return apiFetch<PublicProvider[]>('/api/providers/reorder', {
    method: 'POST',
    body: JSON.stringify({ ids }),
  })
}

export interface ProviderModelSettingsInput {
  modelMap: Record<string, string>
  modelSettings: Record<string, ModelSettings>
}

export function updateProvider(id: string, input: UpdateProviderInput): Promise<PublicProvider> {
  return apiFetch<PublicProvider>(`/api/providers/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function updateProviderModelSettings(
  id: string,
  input: ProviderModelSettingsInput,
): Promise<PublicProvider> {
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
    45_000,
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

export interface UsageHeaderEntry {
  name: string
  value: string
}

export interface UsageRequestDiagnostics {
  method: string
  upstreamUrl: string
  inboundHeaders: UsageHeaderEntry[]
  upstreamHeaders: UsageHeaderEntry[]
  requestBody: string
  requestBodyTruncated: boolean
  responseStatus: number
  responseHeaders: UsageHeaderEntry[]
  responseBody: string
  responseBodyTruncated: boolean
  stream: boolean
}

export function fetchUsageRequests(
  range: UsageRange,
  limit = 50,
  offset = 0,
  security: UsageRequestSecurityFilter = 'all',
): Promise<UsageRequestsPage> {
  const tzOffsetMinutes = -new Date().getTimezoneOffset()
  const params = new URLSearchParams({
    range,
    tzOffsetMinutes: String(tzOffsetMinutes),
    limit: String(limit),
    offset: String(offset),
  })
  if (security !== 'all') params.set('security', security)
  return apiFetch<UsageRequestsPage>(`/api/usage/requests?${params.toString()}`)
}

export function fetchUsageRequestDetail(
  id: string,
): Promise<{ detail: UsageRequestDiagnostics | null }> {
  return apiFetch<{ detail: UsageRequestDiagnostics | null }>(
    `/api/usage/requests/${encodeURIComponent(id)}`,
  )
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

export type CapabilityTarget = 'auto' | 'off' | { model: string }
export type SearchProviderChoice = 'auto' | 'off' | { provider: string }
export type SearchPreference = 'providerFirst' | 'apiFirst'
export type NativeSearchMode = 'native' | 'proxy'
export type SearchApiKind = 'tavily' | 'brave' | 'exa' | 'searxng'

export interface SearchApiView {
  id: string
  kind: SearchApiKind
  name: string
  baseUrl: string
  enabled: boolean
  apiKeyPreviews: string[]
  apiKeyCount: number
}

export interface CapabilitiesConfigView {
  vision: CapabilityTarget
  image: CapabilityTarget
  video: CapabilityTarget
  speechToText: CapabilityTarget
  textToSpeech: CapabilityTarget
  imageResolution: string
  imageTimeoutSecs: number
  search: {
    prefer: SearchPreference
    provider: SearchProviderChoice
    nativeModels: NativeSearchMode
    resultCount: number
    webContentLimit: number
    apis: SearchApiView[]
  }
}

export interface CapabilityModelOption {
  value: string
  providerId: string
  providerName: string
  model: string
  inputTypes: string[]
  capabilities: string[]
  accent?: string
}

export interface CapabilitiesResponse {
  config: CapabilitiesConfigView
  models: CapabilityModelOption[]
}

export interface SearchApiUpdate {
  id: string
  kind: SearchApiKind
  name: string
  baseUrl: string
  enabled: boolean
  apiKeys?: string[]
  clearApiKeys?: boolean
}

export interface CapabilitiesUpdateInput {
  vision: CapabilityTarget
  image: CapabilityTarget
  video: CapabilityTarget
  speechToText: CapabilityTarget
  textToSpeech: CapabilityTarget
  imageResolution: string
  imageTimeoutSecs: number
  search: {
    prefer: SearchPreference
    provider: SearchProviderChoice
    nativeModels: NativeSearchMode
    resultCount: number
    webContentLimit: number
    apis: SearchApiUpdate[]
  }
}

export function fetchCapabilities(): Promise<CapabilitiesResponse> {
  return apiFetch<CapabilitiesResponse>('/api/capabilities')
}

export function updateCapabilities(
  input: CapabilitiesUpdateInput,
): Promise<CapabilitiesResponse> {
  return apiFetch<CapabilitiesResponse>('/api/capabilities', {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export type RouteGroupStrategy = 'order' | 'roundRobin'

export interface RouteGroup {
  id: string
  name: string
  enabled: boolean
  strategy: RouteGroupStrategy
  candidates: string[]
  /** 客户端调用时使用的虚拟模型 ID：`group/<id>`。 */
  modelId: string
}

export interface RouteGroupInput {
  id?: string
  name: string
  enabled?: boolean
  strategy: RouteGroupStrategy
  candidates: string[]
}

export function fetchRouteGroups(): Promise<RouteGroup[]> {
  return apiFetch<RouteGroup[]>('/api/route-groups')
}

export function createRouteGroup(input: RouteGroupInput): Promise<RouteGroup> {
  return apiFetch<RouteGroup>('/api/route-groups', {
    method: 'POST',
    body: JSON.stringify(input),
  })
}

export function updateRouteGroup(id: string, input: RouteGroupInput): Promise<RouteGroup> {
  return apiFetch<RouteGroup>(`/api/route-groups/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function deleteRouteGroup(id: string): Promise<void> {
  return apiFetch<void>(`/api/route-groups/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  })
}

export interface GatewayKey {
  id: string
  name: string
  enabled: boolean
  allowedModels: string[]
  expiresAtMs: number | null
  createdAtMs: number
  keyPreview: string
  expired: boolean
}

export interface CreateGatewayKeyInput {
  name: string
  allowedModels: string[]
  /** 从创建时刻起算的有效期；省略表示长期有效。 */
  ttlMs?: number
}

export interface UpdateGatewayKeyInput {
  name?: string
  enabled?: boolean
  allowedModels?: string[]
  /** 从当前时刻起算的新有效期。 */
  ttlMs?: number
  /** 清除有效期，改为长期有效。 */
  clearExpiry?: boolean
}

export function fetchGatewayKeys(): Promise<GatewayKey[]> {
  return apiFetch<GatewayKey[]>('/api/gateway-keys')
}

export function createGatewayKey(input: CreateGatewayKeyInput): Promise<GatewayKey> {
  return apiFetch<GatewayKey>('/api/gateway-keys', {
    method: 'POST',
    body: JSON.stringify(input),
  })
}

export function updateGatewayKey(id: string, input: UpdateGatewayKeyInput): Promise<GatewayKey> {
  return apiFetch<GatewayKey>(`/api/gateway-keys/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(input),
  })
}

export function deleteGatewayKey(id: string): Promise<void> {
  return apiFetch<void>(`/api/gateway-keys/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  })
}

export function fetchGatewayKeySecret(id: string): Promise<{ key: string }> {
  return apiFetch<{ key: string }>(`/api/gateway-keys/${encodeURIComponent(id)}/key`)
}

export interface FingerprintChallenge {
  id: string
  title: string
  prompt: string
  expectedAnswer?: string
}

export interface FingerprintSample {
  challengeId: string
  ok: boolean
  status?: number
  error?: string
  latencyMs: number
  raw: string
  answer?: string
}

export interface FingerprintTarget {
  model: string
  status: 'pending' | 'running' | 'done' | 'canceled'
  samples: FingerprintSample[]
}

export interface FingerprintRun {
  id: string
  startedAtMs: number
  finishedAtMs?: number | null
  status: 'running' | 'completed' | 'canceled'
  targets: FingerprintTarget[]
}

export function fetchFingerprintChallenges(): Promise<FingerprintChallenge[]> {
  return apiFetch<FingerprintChallenge[]>('/api/fingerprint/challenges')
}

export function startFingerprintRun(models: string[]): Promise<FingerprintRun> {
  return apiFetch<FingerprintRun>('/api/fingerprint/runs', {
    method: 'POST',
    body: JSON.stringify({ models }),
  })
}

export function fetchFingerprintRun(id: string): Promise<FingerprintRun> {
  return apiFetch<FingerprintRun>(`/api/fingerprint/runs/${encodeURIComponent(id)}`)
}

export function cancelFingerprintRun(id: string): Promise<FingerprintRun> {
  return apiFetch<FingerprintRun>(`/api/fingerprint/runs/${encodeURIComponent(id)}/cancel`, {
    method: 'POST',
  })
}

export function fetchFingerprintHistory(): Promise<FingerprintRun[]> {
  return apiFetch<FingerprintRun[]>('/api/fingerprint/history')
}

export function deleteFingerprintHistory(id: string): Promise<void> {
  return apiFetch<void>(`/api/fingerprint/history/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  })
}

export interface RouteTraceAttempt {
  providerId: string
  providerName: string
  model: string
  protocol: string
  ok: boolean
  status?: number
  error?: string
  latencyMs: number
}

export interface RouteTrace {
  id: string
  timestampMs: number
  requestedModel: string
  agent?: string
  inboundProtocol: string
  stream: boolean
  attempts: RouteTraceAttempt[]
  ok: boolean
  status?: number
  error?: string
  totalMs: number
}

export function fetchRouteTraces(): Promise<RouteTrace[]> {
  return apiFetch<RouteTrace[]>('/api/route-traces')
}

export interface DoctorReport {
  status: 'ok' | 'warn'
  checkedAtMs: number
  gateway: { bind: string; port: number; running: boolean }
  providers: { total: number; enabled: number; models: number }
  routeGroups: { total: number; enabled: number }
  gatewayKeys: { total: number; expired: number }
  agents: { total: number; connected: number }
  security: { enabled: boolean }
  delistedModels: { count: number }
  warnings: string[]
}

export function fetchDoctorReport(): Promise<DoctorReport> {
  return apiFetch<DoctorReport>('/api/doctor')
}

export interface DelistedModel {
  providerId: string
  providerName: string
  upstreamModel: string
  reason: string
  status?: number
  detectedAtMs: number
  expiresAtMs: number
}

export function fetchDelistedModels(): Promise<DelistedModel[]> {
  return apiFetch<DelistedModel[]>('/api/delisted-models')
}

export function restoreDelistedModel(
  providerId: string,
  upstreamModel: string,
): Promise<{ restored: boolean }> {
  return apiFetch<{ restored: boolean }>('/api/delisted-models/restore', {
    method: 'POST',
    body: JSON.stringify({ providerId, upstreamModel }),
  })
}

export interface AgentProfileEntry {
  agentId: string
  agentName: string
  model: string
}

export type AgentProfileDriftState = 'matched' | 'model_changed' | 'disconnected' | 'missing'

export interface AgentProfileDrift {
  agentId: string
  agentName: string
  expectedModel: string
  actualModel: string | null
  state: AgentProfileDriftState
}

export interface AgentProfile {
  id: string
  name: string
  entries: AgentProfileEntry[]
  createdAtMs: number
  updatedAtMs: number
  drift: AgentProfileDrift[]
  drifted: number
  inSync: boolean
}

export interface ApplyAgentProfileResult {
  agentId: string
  agentName: string
  model: string
  ok: boolean
  error?: string
}

export interface ApplyAgentProfileResponse {
  profileId: string
  applied: number
  failed: number
  results: ApplyAgentProfileResult[]
}

export function fetchAgentProfiles(): Promise<AgentProfile[]> {
  return apiFetch<AgentProfile[]>('/api/agent-profiles')
}

export function createAgentProfile(name: string): Promise<AgentProfile> {
  return apiFetch<AgentProfile>('/api/agent-profiles', {
    method: 'POST',
    body: JSON.stringify({ name }),
  })
}

export function deleteAgentProfile(id: string): Promise<void> {
  return apiFetch<void>(`/api/agent-profiles/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  })
}

export function applyAgentProfile(id: string): Promise<ApplyAgentProfileResponse> {
  return apiFetch<ApplyAgentProfileResponse>(
    `/api/agent-profiles/${encodeURIComponent(id)}/apply`,
    {
      method: 'POST',
      body: JSON.stringify({}),
    },
  )
}

export type AgentModelScopes = Record<string, string[]>

export interface AgentScopeUpdateResponse {
  agentId: string
  models: string[]
  switchedModel?: string
  warning?: string
  agent?: AgentInfo
}

export function fetchAgentModelScopes(): Promise<AgentModelScopes> {
  return apiFetch<AgentModelScopes>('/api/agent-model-scopes')
}

export function updateAgentModelScope(
  agentId: string,
  models: string[],
): Promise<AgentScopeUpdateResponse> {
  return apiFetch<AgentScopeUpdateResponse>(
    `/api/agents/${encodeURIComponent(agentId)}/scope`,
    {
      method: 'PUT',
      body: JSON.stringify({ models }),
    },
  )
}

