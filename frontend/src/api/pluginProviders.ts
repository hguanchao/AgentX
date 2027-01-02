import type { ClientIdentity } from './client'
import { apiFetch, isTauri } from './http'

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
  protocol?: 'chat' | 'responses' | 'anthropic' | null
  clientIdentity?: ClientIdentity | null
  contextWindow?: number | null
  maxOutput?: number | null
  priceInput?: number | null
  priceOutput?: number | null
  inputTypes?: string[]
  capabilities?: string[]
  reasoningEfforts?: string[]
  aliases?: string[]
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
  rateWas?: number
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
  enabled: boolean
  usage: boolean
  checkin: boolean
  autoCheckin?: boolean
  options?: PluginProviderOption[]
  methods: PluginProviderMethod[]
  accounts: PluginProviderAccount[]
  models: PluginProviderModel[]
  modelSettings?: Record<string, PluginProviderModelSettings>
  extraModels?: string[]
  headers?: Record<string, string>
  extraBody?: Record<string, unknown>
  clientIdentity?: ClientIdentity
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

export interface PluginProviderUsageAction {
  id: string
  label: string
  confirm?: string
  labels?: Record<string, string>
  confirms?: Record<string, string>
}

export interface PluginProviderActionResult {
  message?: string
  messages?: Record<string, string>
  url?: string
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
  actions?: PluginProviderUsageAction[]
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
  /** 后台正在预热宿主；有缓存时会先展示已缓存的供应商列表 */
  refreshing?: boolean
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

export function updatePluginProviderModels(
  provider: string,
  models: string[],
  extraModels: string[] = [],
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/models',
    { method: 'POST', body: JSON.stringify({ provider, models, extraModels }) },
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

export interface PluginProviderModelTestResult {
  ok: boolean
  status: number | null
  model: string
  latencyMs: number
  error?: string
}

export function testPluginProviderModel(
  provider: string,
  model: string,
): Promise<PluginProviderModelTestResult> {
  return apiFetch<PluginProviderModelTestResult>(
    '/api/plugin-providers/test-model',
    { method: 'POST', body: JSON.stringify({ provider, model }) },
    35_000,
  )
}

export function updatePluginProviderAdvanced(
  provider: string,
  input: {
    headers: Record<string, string>
    extraBody: Record<string, unknown>
    clientIdentity: ClientIdentity
  },
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/advanced',
    { method: 'POST', body: JSON.stringify({ provider, ...input }) },
    30_000,
  )
}

export function setPluginProviderEnabled(
  provider: string,
  enabled: boolean,
): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/enabled',
    { method: 'POST', body: JSON.stringify({ provider, enabled }) },
    30_000,
  )
}

export function reorderPluginProviders(ids: string[]): Promise<PluginProvidersCatalog> {
  return apiFetch<PluginProvidersCatalog>(
    '/api/plugin-providers/reorder',
    { method: 'POST', body: JSON.stringify({ ids }) },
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

export function runPluginProviderAction(
  provider: string,
  accountKey: string,
  actionId: string,
): Promise<PluginProviderActionResult> {
  return apiFetch<PluginProviderActionResult>(
    '/api/plugin-providers/action',
    {
      method: 'POST',
      body: JSON.stringify({ provider, accountKey: accountKey ?? null, actionId }),
    },
    60_000,
  )
}

/**
 * Opens the vendor's claim page inside an AgentX webview window, signed in with the
 * account's stored plugin tokens. Returns false when not running in the desktop shell
 * or the page cannot be hosted in-app.
 */
export async function openProviderClaimWindow(
  provider: string,
  accountKey: string,
  url: string,
  title?: string,
): Promise<boolean> {
  if (!isTauri()) return false
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('open_provider_claim_window', { provider, accountKey, url, title })
    return true
  } catch {
    return false
  }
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