import type { Provider } from '@/types'

export type AuthMode = 'apiKey' | 'subscription'
export type SubscriptionKind = 'claudeCode' | 'codex'
export type AccountStatus = 'active' | 'needsReauth' | 'rateLimited' | 'error'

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
  modelMap: Record<string, string>
  modelSettings: Record<string, ModelSettings>
  accent: string
  enabled: boolean
  headers: Record<string, string>
  extraBody: Record<string, unknown>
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