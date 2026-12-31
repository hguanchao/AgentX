import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from 'react'
import * as Dialog from '@radix-ui/react-dialog'
import {
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  LoaderCircle,
  LogIn,
  LogOut,
  Plug,
  RefreshCw,
  Search,
  ShieldCheck,
  SlidersHorizontal,
  TriangleAlert,
  UserRound,
  X,
} from 'lucide-react'
import {
  checkinPluginProvider,
  fetchPluginProviderUsage,
  refreshPluginProviders,
  setPluginProviderAutoCheckin,
  signOutPluginProvider,
  updatePluginProviderModelSettings,
  updatePluginProviderModels,
  type PluginProviderAccount,
  type PluginProviderCheckinRecord,
  type PluginProviderInfo,
  type PluginProviderModel,
  type PluginProviderModelSettings,
  type PluginProvidersCatalog,
  type PluginProviderUsage,
  type PluginProviderUsageWindow,
} from '@/api/client'
import { PluginIcon } from '@/components/PluginIcon'
import { Toggle } from '@/components/Toggle'
import { useToast } from '@/components/Toast'
import { groupModelsByKindAndMaker, modelGroupFor } from '@/utils/modelGroups'
import { lookupModelsDev } from '@/utils/modelsDev'
import { providerIconValue } from '@/utils/pluginIcons'
import styles from './PluginProviderDialog.module.css'
import providerStyles from './ProviderDialog.module.css'

interface PluginProviderDialogProps {
  provider: PluginProviderInfo | null
  open: boolean
  marketIcons: Record<string, string>
  onClose: () => void
  onCatalog: (catalog: PluginProvidersCatalog) => void
  onChanged?: () => Promise<void> | void
  onAddAccount: (provider: PluginProviderInfo) => void
  usageRefreshSeed?: number
}

interface UsageState {
  loading: boolean
  data: PluginProviderUsage | null
  error: string | null
}

interface ModelMenuState {
  modelId: string
  x: number
  y: number
}

interface ModelSettingsDraft {
  contextWindow: string
  maxOutput: string
  priceInput: string
  priceOutput: string
  inputTypes: string[]
  capabilities: string[]
  reasoningEfforts: string[]
}

type ModelSettingsMultiField = 'inputTypes' | 'capabilities' | 'reasoningEfforts'
type ModelSettingsNumberField = 'contextWindow' | 'maxOutput' | 'priceInput' | 'priceOutput'

const MODEL_INPUT_TYPES: Array<[string, string]> = [
  ['text', '文本'],
  ['image', '图片'],
  ['audio', '音频'],
  ['video', '视频'],
  ['pdf', 'PDF'],
]

const MODEL_CAPABILITIES: Array<[string, string]> = [
  ['tools', '工具调用'],
  ['structured_output', '结构化输出'],
  ['reasoning', '推理'],
  ['prompt_cache', '提示缓存'],
  ['web_search', '联网搜索'],
]

const MODEL_REASONING_EFFORTS: Array<[string, string]> = [
  ['off', '关闭'],
  ['low', '低'],
  ['medium', '中'],
  ['high', '高'],
  ['max', '最高'],
]

const MODEL_REASONING_VALUES = MODEL_REASONING_EFFORTS.map(([value]) => value)

function draftFromModel(
  model: PluginProviderModel,
  settings?: PluginProviderModelSettings,
): ModelSettingsDraft {
  const catalog = lookupModelsDev(model.id)
  const contextWindow =
    settings?.contextWindow ?? (model.context > 0 ? model.context : (catalog?.context ?? null))
  const maxOutput =
    settings?.maxOutput ?? (model.output > 0 ? model.output : (catalog?.maxOutput ?? null))
  const inputTypes =
    settings?.inputTypes ??
    (model.inputs.length > 0
      ? model.inputs
      : catalog?.inputTypes?.length
        ? catalog.inputTypes
        : model.image
          ? ['text', 'image']
          : ['text'])
  const capabilities =
    settings?.capabilities ??
    (catalog?.capabilities?.length
      ? catalog.capabilities
      : model.reasoning
        ? ['reasoning']
        : [])
  const variants = model.variants
    .map((variant) => (variant === 'none' ? 'off' : variant))
    .filter((variant) => MODEL_REASONING_VALUES.includes(variant))
  const reasoningEfforts =
    settings?.reasoningEfforts ??
    (variants.length > 0 ? variants : (catalog?.reasoningEfforts ?? []))
  return {
    contextWindow: contextWindow != null ? String(contextWindow) : '',
    maxOutput: maxOutput != null ? String(maxOutput) : '',
    priceInput:
      settings?.priceInput != null
        ? String(settings.priceInput)
        : catalog?.priceInput != null
          ? String(catalog.priceInput)
          : '',
    priceOutput:
      settings?.priceOutput != null
        ? String(settings.priceOutput)
        : catalog?.priceOutput != null
          ? String(catalog.priceOutput)
          : '',
    inputTypes,
    capabilities,
    reasoningEfforts,
  }
}

function buildModelSettings(
  modelId: string,
  draft: ModelSettingsDraft,
):
  | { ok: true; value: PluginProviderModelSettings }
  | { ok: false; error: string } {
  const parsePositive = (raw: string, label: string): number | null | string => {
    const trimmed = raw.trim()
    if (!trimmed) return null
    if (!/^[1-9]\d*$/.test(trimmed) || !Number.isFinite(Number(trimmed))) {
      return `模型「${modelId}」${label}需为正整数`
    }
    return Number(trimmed)
  }
  const parsePrice = (raw: string, label: string): number | null | string => {
    const trimmed = raw.trim()
    if (!trimmed) return null
    if (!/^\d+(\.\d+)?$/.test(trimmed) || !Number.isFinite(Number(trimmed))) {
      return `模型「${modelId}」${label}格式无效`
    }
    return Number(trimmed)
  }
  const contextWindow = parsePositive(draft.contextWindow, '上下文窗口')
  if (typeof contextWindow === 'string') return { ok: false, error: contextWindow }
  const maxOutput = parsePositive(draft.maxOutput, '最大输出')
  if (typeof maxOutput === 'string') return { ok: false, error: maxOutput }
  const priceInput = parsePrice(draft.priceInput, '输入价格')
  if (typeof priceInput === 'string') return { ok: false, error: priceInput }
  const priceOutput = parsePrice(draft.priceOutput, '输出价格')
  if (typeof priceOutput === 'string') return { ok: false, error: priceOutput }
  return {
    ok: true,
    value: {
      contextWindow,
      maxOutput,
      priceInput,
      priceOutput,
      inputTypes: [...draft.inputTypes],
      capabilities: [...draft.capabilities],
      reasoningEfforts: [...draft.reasoningEfforts],
    },
  }
}

async function copyToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    // Fall back for WebViews without async clipboard access.
  }
  try {
    const area = document.createElement('textarea')
    area.value = text
    area.setAttribute('readonly', '')
    area.style.position = 'fixed'
    area.style.opacity = '0'
    document.body.appendChild(area)
    area.select()
    const ok = document.execCommand('copy')
    area.remove()
    return ok
  } catch {
    return false
  }
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function signInExpiredError(message?: string | null): boolean {
  if (!message) return false
  return /(security token has expired|token (?:has )?expired|refresh token.*(?:invalid|revoked|expired)|invalid_grant|sign-in has (?:expired|lapsed)|sign in again|登录已过期|登录过期|未登录|重新登录)/i.test(
    message,
  )
}

function formatNumber(value: number): string {
  if (!Number.isFinite(value)) return '0'
  return new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 1 }).format(value)
}

function formatContext(tokens: number): string {
  if (!tokens || tokens <= 0) return ''
  if (tokens >= 1_000_000) {
    const millions = tokens / 1_000_000
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1)}M`
  }
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`
  return String(tokens)
}

function formatReset(value: string): string {
  if (!value) return ''
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
  const deltaMs = date.getTime() - Date.now()
  if (deltaMs <= 0) return '即将重置'
  const minutes = Math.max(1, Math.round(deltaMs / 60_000))
  if (minutes < 60) return `${minutes} 分钟后重置`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} 小时后重置`
  return `${new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date)} 重置`
}

function formatUntil(value: string): string {
  if (!value) return ''
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
  return new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date)
}

function localizedWindowName(name: string): string {
  const raw = name.trim()
  if (!raw) return '用量'
  switch (raw.toLowerCase()) {
    case 'credits':
      return '积分'
    case 'extra credits':
      return '额外积分'
    case 'total credits':
      return '总积分'
    default:
      return raw
  }
}

function localizedUnit(unit: string): string {
  const raw = unit.trim()
  if (!raw) return ''
  if (raw.toLowerCase() === 'credits') return '积分'
  return raw
}

function usagePercent(window: PluginProviderUsageWindow): number | null {
  if (window.used == null || !Number.isFinite(window.used)) return null
  return Math.max(0, Math.min(100, window.used))
}

function usageDisplay(window: PluginProviderUsageWindow): string {
  const display = window.display.trim()
  if (display) {
    const unit = localizedUnit(window.unit)
    return unit ? `${display} ${unit}` : display
  }
  if (window.limit > 0) {
    const unit = localizedUnit(window.unit)
    return `${formatNumber(window.amount)} / ${formatNumber(window.limit)}${unit ? ` ${unit}` : ''}`
  }
  return ''
}

function isCheckinDone(record: PluginProviderCheckinRecord | null | undefined): boolean {
  return record?.outcome === 'claimed' || record?.outcome === 'done'
}

function checkinSummary(record: PluginProviderCheckinRecord): {
  label: string
  tone: 'ok' | 'warn' | 'error'
} {
  const message = record.message.trim()
  switch (record.outcome) {
    case 'claimed':
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? ` · 连续 ${record.streak} 天` : ''
      return { label: `今日已签到${credit}${streak}`, tone: 'ok' }
    }
    case 'ineligible':
      return { label: message ? `当前不可签到：${message}` : '当前不可签到', tone: 'warn' }
    case 'inactive':
      return { label: message ? `当前无签到活动：${message}` : '当前无签到活动', tone: 'warn' }
    case 'captcha':
      return {
        label: message ? `需要验证码：${message}` : '需要验证码，请在供应商页面签到',
        tone: 'warn',
      }
    case 'action_required':
      return {
        label: message ? `需在供应商页面完成：${message}` : '需在供应商页面完成签到',
        tone: 'warn',
      }
    default:
      return { label: message ? `签到失败：${message}` : '签到失败', tone: 'error' }
  }
}

function notifyCatalogCheckin(
  showToast: (tone: 'success' | 'info' | 'warn' | 'error', message: string) => void,
  providerName: string,
  record: PluginProviderCheckinRecord | null | undefined,
  single: boolean,
) {
  if (!record) {
    showToast(single ? 'info' : 'success', single ? `${providerName} 已提交签到` : `${providerName} 签到完成`)
    return
  }
  switch (record.outcome) {
    case 'claimed': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? `，连续 ${record.streak} 天` : ''
      showToast('success', `签到成功${credit}${streak}`)
      return
    }
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      showToast('info', `今日已签到${credit}`)
      return
    }
    case 'ineligible':
      showToast('info', record.message ? `当前不可签到：${record.message}` : '当前不可签到')
      return
    case 'inactive':
      showToast('info', record.message ? `当前无签到活动：${record.message}` : '当前无签到活动')
      return
    case 'captcha':
      showToast(
        'warn',
        record.message ? `签到需要验证码：${record.message}` : '签到需要验证码，请在供应商页面完成签到',
      )
      return
    case 'action_required':
      showToast(
        'warn',
        record.message
          ? `签到需在供应商页面完成：${record.message}`
          : '签到需在供应商页面完成',
      )
      return
    default:
      showToast('error', record.message ? `签到失败：${record.message}` : '签到失败')
  }
}

function providerAccountTitle(account: PluginProviderAccount): string {
  return account.label || account.accountId || account.key
}

export function PluginProviderDialog({
  provider,
  open,
  marketIcons,
  onClose,
  onCatalog,
  onChanged,
  onAddAccount,
  usageRefreshSeed,
}: PluginProviderDialogProps) {
  const { showToast } = useToast()
  const providerId = provider?.id ?? null
  const [selectedModels, setSelectedModels] = useState<Set<string>>(new Set())
  const [autoCheckin, setAutoCheckin] = useState(false)
  const [modelQuery, setModelQuery] = useState('')
  const [contextMenu, setContextMenu] = useState<ModelMenuState | null>(null)
  const [modelSettingsId, setModelSettingsId] = useState<string | null>(null)
  const [modelSettingsDraft, setModelSettingsDraft] = useState<ModelSettingsDraft | null>(null)
  const [modelSettingsInitial, setModelSettingsInitial] = useState<ModelSettingsDraft | null>(null)
  const [modelSettingsSaving, setModelSettingsSaving] = useState(false)
  const [usage, setUsage] = useState<Record<string, UsageState>>({})
  const [busy, setBusy] = useState<string | null>(null)
  const usageRunRef = useRef(0)

  const accountSignature = (provider?.accounts ?? []).map((account) => account.key).join('|')
  const modelsSignature = (provider?.models ?? [])
    .map((model) => `${model.id}:${model.selected === false ? 0 : 1}`)
    .join('|')

  // Reset drafts only when another provider is opened.
  useEffect(() => {
    if (!provider) return
    setSelectedModels(
      new Set(provider.models.filter((model) => model.selected !== false).map((model) => model.id)),
    )
    setAutoCheckin(Boolean(provider.autoCheckin))
    setModelQuery('')
    setContextMenu(null)
    setModelSettingsId(null)
    setModelSettingsDraft(null)
    setModelSettingsInitial(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId])

  // Keep drafts in sync when the catalog changes saved values (e.g. refresh).
  useEffect(() => {
    if (!provider) return
    setSelectedModels(
      new Set(provider.models.filter((model) => model.selected !== false).map((model) => model.id)),
    )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [modelsSignature])

  useEffect(() => {
    if (!provider) return
    setAutoCheckin(Boolean(provider.autoCheckin))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, provider?.autoCheckin])

  const loadUsageForAccount = useCallback(
    async (pid: string, accountKey: string, run: number) => {
      setUsage((prev) => ({
        ...prev,
        [accountKey]: {
          loading: true,
          data: prev[accountKey]?.data ?? null,
          error: null,
        },
      }))
      try {
        const data = await fetchPluginProviderUsage(pid, accountKey)
        if (run !== usageRunRef.current) return
        setUsage((prev) => ({
          ...prev,
          [accountKey]: { loading: false, data, error: null },
        }))
      } catch (err) {
        if (run !== usageRunRef.current) return
        setUsage((prev) => ({
          ...prev,
          [accountKey]: {
            loading: false,
            data: prev[accountKey]?.data ?? null,
            error: errorText(err),
          },
        }))
      }
    },
    [],
  )

  useEffect(() => {
    const run = ++usageRunRef.current
    if (!provider || !provider.usage) {
      setUsage({})
      return
    }
    const accounts = provider.accounts
    if (accounts.length === 0) {
      setUsage({})
      return
    }
    setUsage((prev) => {
      const next: Record<string, UsageState> = {}
      for (const account of accounts) {
        next[account.key] = {
          loading: true,
          data: prev[account.key]?.data ?? null,
          error: null,
        }
      }
      return next
    })
    for (const account of accounts) {
      void loadUsageForAccount(provider.id, account.key, run)
    }
    return () => {
      usageRunRef.current += 1
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, accountSignature, provider?.usage, loadUsageForAccount, usageRefreshSeed])

  const models = provider?.models ?? []
  const selectedModelsFromProvider = useMemo(
    () => new Set(models.filter((model) => model.selected !== false).map((model) => model.id)),
    [models],
  )
  const modelsDirty =
    models.length > 0 &&
    (selectedModels.size !== selectedModelsFromProvider.size ||
      [...selectedModels].some((id) => !selectedModelsFromProvider.has(id)))
  const autoDirty = Boolean(provider?.autoCheckin) !== autoCheckin
  const dirty = modelsDirty || autoDirty
  const pendingCheckinCount =
    provider?.accounts.filter((account) => !isCheckinDone(account.checkinRecord)).length ?? 0

  if (!provider || !open) {
    return null
  }

  const filteredModels = models.filter((model) => {
    const keyword = modelQuery.trim().toLowerCase()
    if (!keyword) return true
    return `${model.name}\n${model.id}\n${model.tag}`.toLowerCase().includes(keyword)
  })
  const modelSections = groupModelsByKindAndMaker(filteredModels)

  const openModelMenu = (event: ReactMouseEvent<HTMLButtonElement>, modelId: string) => {
    event.preventDefault()
    event.stopPropagation()
    let x = event.clientX
    let y = event.clientY
    if (x === 0 && y === 0) {
      const rect = event.currentTarget.getBoundingClientRect()
      x = rect.left
      y = rect.bottom + 4
    }
    setContextMenu({ modelId, x, y })
  }

  const handleCopyModelId = async (modelId: string) => {
    const ok = await copyToClipboard(`${provider.id}/${modelId}`)
    showToast(ok ? 'success' : 'error', ok ? '已复制模型 ID' : '复制模型 ID 失败')
  }

  const openModelSettings = (modelId: string) => {
    const model = models.find((item) => item.id === modelId)
    if (!model) return
    const initial = draftFromModel(model, provider.modelSettings?.[modelId])
    setContextMenu(null)
    setModelSettingsId(modelId)
    setModelSettingsDraft(initial)
    setModelSettingsInitial(initial)
  }

  const updateModelSettingNumber = (field: ModelSettingsNumberField, value: string) => {
    setModelSettingsDraft((prev) => (prev ? { ...prev, [field]: value } : prev))
  }

  const toggleModelSettingValue = (field: ModelSettingsMultiField, value: string) => {
    setModelSettingsDraft((prev) => {
      if (!prev) return prev
      const list = prev[field]
      const next = list.includes(value) ? list.filter((item) => item !== value) : [...list, value]
      return { ...prev, [field]: next }
    })
  }

  const handleSaveModelSettings = async () => {
    if (!modelSettingsId || !modelSettingsDraft || modelSettingsSaving) return
    if (
      modelSettingsInitial &&
      JSON.stringify(modelSettingsInitial) === JSON.stringify(modelSettingsDraft)
    ) {
      setModelSettingsId(null)
      return
    }
    const built = buildModelSettings(modelSettingsId, modelSettingsDraft)
    if (!built.ok) {
      showToast('error', built.error)
      return
    }
    setModelSettingsSaving(true)
    try {
      const next = await updatePluginProviderModelSettings(
        provider.id,
        modelSettingsId,
        built.value,
      )
      onCatalog(next)
      showToast('success', `已保存 ${modelSettingsId} 模型设置`)
      setModelSettingsId(null)
    } catch (err) {
      showToast('error', `保存模型设置失败：${errorText(err)}`)
    } finally {
      setModelSettingsSaving(false)
    }
  }

  const handleResetModelSettings = async () => {
    if (!modelSettingsId || modelSettingsSaving) return
    setModelSettingsSaving(true)
    try {
      const next = await updatePluginProviderModelSettings(provider.id, modelSettingsId, null)
      onCatalog(next)
      showToast('success', `已恢复 ${modelSettingsId} 默认设置`)
      setModelSettingsId(null)
    } catch (err) {
      showToast('error', `恢复模型默认设置失败：${errorText(err)}`)
    } finally {
      setModelSettingsSaving(false)
    }
  }

  const toggleModel = (id: string) => {
    setSelectedModels((prev) => {
      const next = new Set(prev)
      if (next.has(id)) {
        next.delete(id)
      } else {
        next.add(id)
      }
      return next
    })
  }

  const handleAutoCheckinChange = () => {
    setAutoCheckin((value) => !value)
  }

  const handleRefreshModels = async () => {
    if (busy) return
    setBusy('refresh')
    try {
      const next = await refreshPluginProviders(provider.id)
      onCatalog(next)
      const updated = next.providers.find((item) => item.id === provider.id)
      if (updated) {
        setSelectedModels(
          new Set(
            updated.models.filter((model) => model.selected !== false).map((model) => model.id),
          ),
        )
      }
      showToast(
        'success',
        `已刷新 ${provider.name} 的模型列表，共 ${updated?.models.length ?? 0} 个模型`,
      )
    } catch (err) {
      showToast('error', `刷新 ${provider.name} 模型列表失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleSignOut = async (account: PluginProviderAccount) => {
    const busyKey = `signout:${account.key}`
    if (busy) return
    setBusy(busyKey)
    try {
      const next = await signOutPluginProvider(provider.id, account.key)
      onCatalog(next)
      await onChanged?.()
      showToast('success', `已退出 ${provider.name} 的账号 ${providerAccountTitle(account)}`)
    } catch (err) {
      showToast('error', `退出 ${provider.name} 账号失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleUsageRefresh = async (accountKey: string) => {
    if (!provider.usage) return
    const busyKey = `usage:${accountKey}`
    if (busy) return
    setBusy(busyKey)
    try {
      await loadUsageForAccount(provider.id, accountKey, usageRunRef.current)
    } finally {
      setBusy(null)
    }
  }

  const handleCheckin = async (accountKey?: string) => {
    const busyKey = accountKey ? `checkin:${accountKey}` : 'checkin:all'
    if (busy) return
    setBusy(busyKey)
    try {
      const next = await checkinPluginProvider(provider.id, accountKey)
      onCatalog(next)
      const updated = next.providers.find((item) => item.id === provider.id)
      if (accountKey) {
        const account = updated?.accounts.find((item) => item.key === accountKey)
        notifyCatalogCheckin(showToast, provider.name, account?.checkinRecord, true)
        if (provider.usage) {
          void loadUsageForAccount(provider.id, accountKey, usageRunRef.current)
        }
      } else {
        const records = (updated?.accounts ?? [])
          .map((account) => account.checkinRecord)
          .filter((record): record is PluginProviderCheckinRecord => Boolean(record))
        const failed = records.filter((record) => record.outcome === 'failed').length
        const claimed = records.filter((record) => record.outcome === 'claimed').length
        const done = records.filter((record) => record.outcome === 'done').length
        const other = records.length - failed - claimed - done
        if (records.length === 0) {
          showToast('info', `${provider.name} 未返回签到结果`)
        } else if (failed > 0) {
          showToast(
            'error',
            `签到完成：${claimed} 个成功，${done} 个已签到${other > 0 ? `，${other} 个需处理` : ''}，${failed} 个失败`,
          )
        } else {
          showToast(
            'success',
            `签到完成：${claimed} 个成功，${done} 个已签到${other > 0 ? `，${other} 个需处理` : ''}`,
          )
        }
        if (provider.usage) {
          for (const account of updated?.accounts ?? []) {
            void loadUsageForAccount(provider.id, account.key, usageRunRef.current)
          }
        }
      }
    } catch (err) {
      showToast('error', `签到失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleSave = async () => {
    if (busy || !dirty) return
    setBusy('save')
    try {
      let latestCatalog: PluginProvidersCatalog | null = null
      let latestProvider = provider
      if (modelsDirty) {
        const listed = new Set(latestProvider.models.map((model) => model.id))
        const chosen = latestProvider.models
          .map((model) => model.id)
          .filter((id) => listed.has(id) && selectedModels.has(id))
        latestCatalog = await updatePluginProviderModels(provider.id, chosen)
        latestProvider = latestCatalog.providers.find((item) => item.id === provider.id) ?? latestProvider
        onCatalog(latestCatalog)
      }
      if (autoDirty) {
        latestCatalog = await setPluginProviderAutoCheckin(provider.id, autoCheckin)
        latestProvider = latestCatalog.providers.find((item) => item.id === provider.id) ?? latestProvider
        onCatalog(latestCatalog)
      }
      showToast('success', `已保存 ${provider.name} 配置并生效`)
      onClose()
    } catch (err) {
      showToast('error', `保存 ${provider.name} 配置失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const signedIn = provider.signedIn && provider.accounts.length > 0
  const website = provider.website.trim()

  return (
    <Dialog.Root open={open} onOpenChange={(nextOpen) => !nextOpen && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className={styles.backdrop} />
        <Dialog.Content
          className={styles.modal}
          aria-describedby={undefined}
          onEscapeKeyDown={(event) => {
            if (contextMenu) {
              event.preventDefault()
              setContextMenu(null)
            }
          }}
        >
          <div className={styles.header}>
            <div className={styles.headerMain}>
              <span className={styles.avatar} aria-hidden="true">
                <PluginIcon
                  icon={providerIconValue(provider, marketIcons)}
                  size={20}
                  fallback={<Plug size={19} strokeWidth={1.8} aria-hidden="true" />}
                />
              </span>
              <div className={styles.heading}>
                <div className={styles.titleRow}>
                  <Dialog.Title className={styles.title}>{provider.name}</Dialog.Title>
                  <code className={styles.idChip}>{provider.id}</code>
                  {signedIn ? (
                    <span className={styles.signedTag}>
                      <ShieldCheck size={11} strokeWidth={2} aria-hidden="true" />
                      已登录 {provider.accounts.length} 个账号
                    </span>
                  ) : (
                    <span className={styles.unsignedTag}>未登录</span>
                  )}
                </div>
                <div className={styles.subTitle}>
                  <span className={styles.apiUrl} title={provider.api}>
                    {provider.api || '订阅供应商'}
                  </span>
                  {website ? (
                    <a
                      className={styles.websiteLink}
                      href={website}
                      target="_blank"
                      rel="noreferrer"
                    >
                      {website.replace(/^https:\/\//, '')}
                      <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
                    </a>
                  ) : null}
                </div>
              </div>
            </div>
            <Dialog.Close asChild>
              <button type="button" className={styles.closeBtn} aria-label="关闭">
                <X size={16} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </Dialog.Close>
          </div>

          <div className={styles.body}>
            <section className={styles.section}>
              <div className={styles.sectionHead}>
                <div className={styles.sectionTitleRow}>
                  <span className={styles.sectionTitle}>账号</span>
                  {provider.checkin ? (
                    <span className={styles.autoCheckin}>
                      <span>每日自动签到</span>
                      <Toggle
                        checked={autoCheckin}
                        onChange={handleAutoCheckinChange}
                        label="每日自动签到"
                      />
                    </span>
                  ) : null}
                </div>
                <div className={styles.sectionActions}>
                  {provider.checkin && provider.accounts.length > 1 && pendingCheckinCount > 0 ? (
                    <button
                      type="button"
                      className={styles.ghostBtn}
                      disabled={busy !== null}
                      onClick={() => void handleCheckin()}
                    >
                      {busy === 'checkin:all' ? (
                        <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                      ) : (
                        <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                      )}
                      全部签到
                    </button>
                  ) : null}
                  {provider.methods.length > 0 ? (
                    <button
                      type="button"
                      className={styles.primaryGhostBtn}
                      disabled={busy !== null}
                      onClick={() => onAddAccount(provider)}
                    >
                      <LogIn size={12} strokeWidth={2} aria-hidden="true" />
                      {signedIn ? '添加账号' : '登录'}
                    </button>
                  ) : null}
                </div>
              </div>

              {provider.accounts.length === 0 ? (
                <div className={styles.emptyBox}>
                  <span>尚未登录账号，登录后即可查看用量与管理模型。</span>
                </div>
              ) : (
                <div className={styles.accountList}>
                  {provider.accounts.map((account) => {
                    const usageState = usage[account.key]
                    const record = account.checkinRecord
                    const summary = record ? checkinSummary(record) : null
                    const checkinDone = isCheckinDone(record)
                    const checkinBusy = busy === `checkin:${account.key}`
                    const usageSignIn = usageState?.data?.signIn
                    const signInExpired =
                      usageSignIn === 'expired' ||
                      (usageSignIn !== 'kept' &&
                        usageSignIn !== 'renewed' &&
                        signInExpiredError(usageState?.data?.error)) ||
                      signInExpiredError(usageState?.error) ||
                      (!usageState?.data && Boolean(account.lapsed))
                    return (
                      <article key={account.key} className={styles.accountCard}>
                        <div className={styles.accountHead}>
                          <div className={styles.accountIdentity}>
                            <UserRound size={14} strokeWidth={1.8} aria-hidden="true" />
                            <span className={styles.accountLabel} title={account.key}>
                              {providerAccountTitle(account)}
                            </span>
                            {signInExpired ? (
                              <span className={styles.expiredTag}>登录已过期</span>
                            ) : null}
                            {usageState?.data?.plan || account.plan ? (
                              <span className={styles.planTag}>
                                {usageState?.data?.plan || account.plan}
                              </span>
                            ) : null}
                            {account.accountId && account.accountId !== account.label ? (
                              <span className={styles.accountSub} title={account.accountId}>
                                {account.accountId}
                              </span>
                            ) : null}
                          </div>
                          <div className={styles.accountActions}>
                            {provider.checkin && !checkinDone && !signInExpired ? (
                              <button
                                type="button"
                                className={styles.ghostBtn}
                                disabled={busy !== null}
                                onClick={() => void handleCheckin(account.key)}
                              >
                                {checkinBusy ? (
                                  <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                ) : (
                                  <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                                )}
                                {summary?.tone === 'error' ? '重试签到' : '签到'}
                              </button>
                            ) : null}
                            {signInExpired && provider.methods.length > 0 ? (
                              <button
                                type="button"
                                className={styles.primaryGhostBtn}
                                disabled={busy !== null}
                                onClick={() => onAddAccount(provider)}
                              >
                                <LogIn size={12} strokeWidth={2} aria-hidden="true" />
                                重新登录
                              </button>
                            ) : null}
                            {provider.usage ? (
                              <button
                                type="button"
                                className={styles.iconGhostBtn}
                                disabled={busy !== null}
                                aria-label={`刷新 ${providerAccountTitle(account)} 用量`}
                                title="刷新用量"
                                onClick={() => void handleUsageRefresh(account.key)}
                              >
                                <RefreshCw
                                  size={12}
                                  strokeWidth={1.9}
                                  className={
                                    usageState?.loading || busy === `usage:${account.key}`
                                      ? styles.spin
                                      : undefined
                                  }
                                  aria-hidden="true"
                                />
                              </button>
                            ) : null}
                            <button
                              type="button"
                              className={`${styles.ghostBtn} ${styles.dangerBtn}`}
                              disabled={busy !== null}
                              onClick={() => void handleSignOut(account)}
                            >
                              {busy === `signout:${account.key}` ? (
                                <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                              ) : (
                                <LogOut size={12} strokeWidth={1.9} aria-hidden="true" />
                              )}
                              退出
                            </button>
                          </div>
                        </div>

                        {provider.usage ? (
                          <div className={styles.usageBox}>
                            {usageState?.error && !usageState.data && !signInExpired ? (
                              <div className={styles.usageError}>
                                <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
                                <span>读取用量失败：{usageState.error}</span>
                              </div>
                            ) : null}
                            {signInExpired && !usageState?.data ? (
                              <div className={styles.usageNotice}>
                                <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
                                <span>登录已过期，请重新登录</span>
                              </div>
                            ) : null}
                            {usageState?.data ? (
                              <>
                                {usageState.data.kind === 'balance' && usageState.data.balance ? (
                                  <div className={styles.usageLine}>
                                    <span>余额</span>
                                    <strong>{usageState.data.balance}</strong>
                                  </div>
                                ) : null}
                                {signInExpired ? (
                                  <div className={styles.usageNotice}>
                                    <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
                                    <span>登录已过期，请重新登录</span>
                                  </div>
                                ) : null}
                                {usageState.data.error && !signInExpired ? (
                                  <div className={styles.usageNotice}>
                                    <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
                                    <span>{usageState.data.error}</span>
                                  </div>
                                ) : null}
                                {usageState.data.notRead ? (
                                  <div className={styles.usageMuted}>暂未读取到用量信息</div>
                                ) : null}
                                {(usageState.data.windows ?? []).map((window, index) => {
                                  const percent = usagePercent(window)
                                  const display = usageDisplay(window)
                                  const reset = formatReset(window.resetsAt)
                                  const runsOut = window.runsOutAt
                                    ? formatUntil(window.runsOutAt)
                                    : ''
                                  const unit = localizedUnit(window.unit)
                                  return (
                                    <div
                                      key={`${window.name}-${window.model}-${index}`}
                                      className={styles.usageWindow}
                                      data-dim={window.aside || undefined}
                                    >
                                      <div className={styles.usageWindowHead}>
                                        <span className={styles.usageWindowName}>
                                          {localizedWindowName(window.name || window.model)}
                                        </span>
                                        <span className={styles.usageWindowMeta}>
                                          {display}
                                          {percent != null
                                            ? `${display ? ' · ' : ''}已用 ${formatNumber(percent)}%`
                                            : ''}
                                          {reset ? ` · ${reset}` : ''}
                                        </span>
                                      </div>
                                      {percent != null ? (
                                        <div className={styles.usageBar} aria-hidden="true">
                                          <i style={{ width: `${percent}%` }} />
                                        </div>
                                      ) : null}
                                      {window.runsOut > 0 && runsOut ? (
                                        <div className={styles.usageFootnote}>
                                          约 {formatNumber(window.runsOut)} {unit || '额度'}将于{' '}
                                          {runsOut} 到期
                                        </div>
                                      ) : null}
                                    </div>
                                  )
                                })}
                                {(usageState.data.windows ?? []).length === 0 &&
                                !usageState.data.error &&
                                !usageState.data.balance &&
                                !usageState.data.notRead ? (
                                  <div className={styles.usageMuted}>暂无用量窗口</div>
                                ) : null}
                              </>
                            ) : usageState?.loading ? (
                              <div className={styles.usageLoading}>
                                <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                <span>正在读取用量…</span>
                              </div>
                            ) : null}
                          </div>
                        ) : null}

                        {record && summary ? (
                          <div className={styles.checkinLine} data-tone={summary.tone}>
                            <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                            <span>{summary.label}</span>
                          </div>
                        ) : provider.checkin ? (
                          <div className={styles.checkinLine} data-tone="muted">
                            <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                            <span>今日尚未签到</span>
                          </div>
                        ) : null}
                      </article>
                    )
                  })}
                </div>
              )}
            </section>

            <section className={styles.section}>
              <div className={styles.sectionHead}>
                <div className={styles.sectionTitleRow}>
                  <span className={styles.sectionTitle}>模型</span>
                  {models.length > 0 ? (
                    <span className={styles.count}>
                      已选 {selectedModels.size} / {models.length}
                    </span>
                  ) : null}
                  {provider.listError ? (
                    <span className={styles.listError} title={provider.listError}>
                      <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
                      获取模型列表失败：{provider.listError}
                    </span>
                  ) : null}
                </div>
                <div className={styles.sectionActions}>
                  <button
                    type="button"
                    className={styles.ghostBtn}
                    disabled={busy !== null}
                    onClick={() => void handleRefreshModels()}
                  >
                    <RefreshCw
                      size={12}
                      strokeWidth={1.9}
                      className={busy === 'refresh' ? styles.spin : undefined}
                      aria-hidden="true"
                    />
                    重新获取模型
                  </button>
                </div>
              </div>

              {models.length === 0 ? (
                <div className={styles.emptyBox}>
                  <span>{signedIn ? '暂无可选模型' : '登录账号后可查看并选择模型'}</span>
                </div>
              ) : (
                <>
                  <div className={styles.modelToolbar}>
                    <div className={styles.modelSearch}>
                      <Search size={13} strokeWidth={1.8} aria-hidden="true" />
                      <input
                        value={modelQuery}
                        onChange={(event) => setModelQuery(event.target.value)}
                        placeholder={`筛选 ${models.length} 个模型…`}
                        aria-label="筛选模型"
                        spellCheck={false}
                      />
                    </div>
                    <button
                      type="button"
                      className={styles.ghostBtn}
                      onClick={() =>
                        setSelectedModels(new Set(filteredModels.map((model) => model.id)))
                      }
                    >
                      全选
                    </button>
                    <button
                      type="button"
                      className={styles.ghostBtn}
                      onClick={() =>
                        setSelectedModels((prev) => {
                          const next = new Set(prev)
                          for (const model of filteredModels) next.delete(model.id)
                          return next
                        })
                      }
                    >
                      清空
                    </button>
                  </div>
                  {filteredModels.length === 0 ? (
                    <div className={styles.emptyBox}>
                      <span>没有匹配的模型</span>
                    </div>
                  ) : (
                    <div className={styles.modelGroups}>
                      {modelSections.map((section) => (
                        <section key={section.kind} className={styles.modelKindSection}>
                          <div className={styles.modelKindHead}>
                            <span className={styles.modelKindLabel}>{section.label}</span>
                            <span className={styles.modelKindCount}>{section.count}</span>
                          </div>
                          <div className={styles.modelFamilyList}>
                            {section.groups.map(([group, groupModels]) => (
                              <div key={group} className={styles.modelGroup}>
                                <span className={styles.modelGroupLabel}>{group}</span>
                                <div className={styles.modelGroupChips}>
                                  {groupModels.map((model) => (
                                    <ModelChip
                                      key={model.id}
                                      model={model}
                                      settings={provider.modelSettings?.[model.id]}
                                      selected={selectedModels.has(model.id)}
                                      onToggle={() => toggleModel(model.id)}
                                      onContextMenu={(event) => openModelMenu(event, model.id)}
                                    />
                                  ))}
                                </div>
                              </div>
                            ))}
                          </div>
                        </section>
                      ))}
                    </div>
                  )}
                </>
              )}
            </section>

          </div>

          <div className={styles.footer}>
            <span className={styles.footerHint}>
              {provider.autoCheckin && autoCheckin
                ? '每日自动签到已开启，保存后按北京时间每日执行一次'
                : models.length > 0
                  ? '模型选择保存后生效'
                  : ''}
            </span>
            <div className={styles.footerActions}>
              <Dialog.Close asChild>
                <button type="button" className={styles.ghostBtn} disabled={busy === 'save'}>
                  关闭
                </button>
              </Dialog.Close>
              <button
                type="button"
                className={styles.primaryBtn}
                disabled={busy !== null || !dirty}
                onClick={() => void handleSave()}
              >
                {busy === 'save' ? (
                  <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                ) : null}
                {busy === 'save' ? '保存中…' : '保存修改'}
              </button>
            </div>
          </div>

          {contextMenu ? (
            <ModelMenu
              x={contextMenu.x}
              y={contextMenu.y}
              modelId={contextMenu.modelId}
              selected={selectedModels.has(contextMenu.modelId)}
              onCopy={() => {
                const id = contextMenu.modelId
                setContextMenu(null)
                void handleCopyModelId(id)
              }}
              onToggle={() => {
                const id = contextMenu.modelId
                setContextMenu(null)
                toggleModel(id)
              }}
              onSettings={() => {
                const id = contextMenu.modelId
                openModelSettings(id)
              }}
              onClose={() => setContextMenu(null)}
            />
          ) : null}

          {modelSettingsId && modelSettingsDraft ? (
            <Dialog.Root
              open
              onOpenChange={(nextOpen) => {
                if (!nextOpen && !modelSettingsSaving) setModelSettingsId(null)
              }}
            >
              <Dialog.Portal>
                <Dialog.Overlay className={providerStyles.modelBackdrop} />
                <Dialog.Content
                  className={providerStyles.modelSheet}
                  aria-describedby={undefined}
                  tabIndex={-1}
                >
                  <header className={providerStyles.msHead}>
                    <div className={providerStyles.msHeadLeft}>
                      <span className={providerStyles.msIcon} aria-hidden="true">
                        <SlidersHorizontal size={16} strokeWidth={1.8} />
                      </span>
                      <div className={providerStyles.msTitleWrap}>
                        <Dialog.Title className={providerStyles.msTitle}>模型设置</Dialog.Title>
                        <p className={providerStyles.msSub}>
                          {provider.name} · {modelSettingsId} · {modelGroupFor(modelSettingsId)}
                        </p>
                      </div>
                    </div>
                    <button
                      type="button"
                      className={providerStyles.msDone}
                      disabled={modelSettingsSaving}
                      onClick={() => void handleSaveModelSettings()}
                    >
                      {modelSettingsSaving ? '保存中…' : '完成'}
                    </button>
                  </header>

                  <div className={providerStyles.msBody}>
                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>上下文与输出</span>
                        </div>
                      </div>
                      <div className={providerStyles.msGrid2}>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>上下文窗口</span>
                          <span className={providerStyles.msInputWrap}>
                            <input
                              value={modelSettingsDraft.contextWindow}
                              onChange={(event) =>
                                updateModelSettingNumber('contextWindow', event.target.value)
                              }
                              inputMode="numeric"
                              placeholder={
                                models.find((item) => item.id === modelSettingsId)?.context
                                  ? `默认 ${models.find((item) => item.id === modelSettingsId)?.context}`
                                  : '如 128000'
                              }
                              autoComplete="off"
                            />
                            <span className={providerStyles.msUnit}>tokens</span>
                          </span>
                        </label>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>最大输出</span>
                          <span className={providerStyles.msInputWrap}>
                            <input
                              value={modelSettingsDraft.maxOutput}
                              onChange={(event) =>
                                updateModelSettingNumber('maxOutput', event.target.value)
                              }
                              inputMode="numeric"
                              placeholder="如 8192"
                              autoComplete="off"
                            />
                            <span className={providerStyles.msUnit}>tokens</span>
                          </span>
                        </label>
                      </div>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>价格</span>
                        </div>
                      </div>
                      <div className={providerStyles.msGrid2}>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>输入价格</span>
                          <span className={providerStyles.msInputWrap}>
                            <span className={providerStyles.msPrefix}>$</span>
                            <input
                              value={modelSettingsDraft.priceInput}
                              onChange={(event) =>
                                updateModelSettingNumber('priceInput', event.target.value)
                              }
                              inputMode="decimal"
                              placeholder="0.00"
                              autoComplete="off"
                            />
                            <span className={providerStyles.msUnit}>/ 1M</span>
                          </span>
                        </label>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>输出价格</span>
                          <span className={providerStyles.msInputWrap}>
                            <span className={providerStyles.msPrefix}>$</span>
                            <input
                              value={modelSettingsDraft.priceOutput}
                              onChange={(event) =>
                                updateModelSettingNumber('priceOutput', event.target.value)
                              }
                              inputMode="decimal"
                              placeholder="0.00"
                              autoComplete="off"
                            />
                            <span className={providerStyles.msUnit}>/ 1M</span>
                          </span>
                        </label>
                      </div>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>输入类型</span>
                        </div>
                      </div>
                      <div className={providerStyles.msChips} role="group" aria-label="输入类型">
                        {MODEL_INPUT_TYPES.map(([value, label]) => {
                          const active = modelSettingsDraft.inputTypes.includes(value)
                          return (
                            <button
                              key={value}
                              type="button"
                              className={providerStyles.msChoice}
                              data-selected={active}
                              aria-pressed={active}
                              onClick={() => toggleModelSettingValue('inputTypes', value)}
                            >
                              <span className={providerStyles.msChoiceCheck}>
                                <Check size={10} strokeWidth={2.6} aria-hidden="true" />
                              </span>
                              <span>{label}</span>
                            </button>
                          )
                        })}
                      </div>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>模型能力</span>
                        </div>
                      </div>
                      <div className={providerStyles.msChips} role="group" aria-label="模型能力">
                        {MODEL_CAPABILITIES.map(([value, label]) => {
                          const active = modelSettingsDraft.capabilities.includes(value)
                          return (
                            <button
                              key={value}
                              type="button"
                              className={providerStyles.msChoice}
                              data-selected={active}
                              aria-pressed={active}
                              onClick={() => toggleModelSettingValue('capabilities', value)}
                            >
                              <span className={providerStyles.msChoiceCheck}>
                                <Check size={10} strokeWidth={2.6} aria-hidden="true" />
                              </span>
                              <span>{label}</span>
                            </button>
                          )
                        })}
                      </div>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>推理强度</span>
                        </div>
                      </div>
                      <div className={providerStyles.msChips} role="group" aria-label="推理强度">
                        {MODEL_REASONING_EFFORTS.map(([value, label]) => {
                          const active = modelSettingsDraft.reasoningEfforts.includes(value)
                          return (
                            <button
                              key={value}
                              type="button"
                              className={providerStyles.msChoice}
                              data-selected={active}
                              aria-pressed={active}
                              onClick={() => toggleModelSettingValue('reasoningEfforts', value)}
                            >
                              <span className={providerStyles.msChoiceCheck}>
                                <Check size={10} strokeWidth={2.6} aria-hidden="true" />
                              </span>
                              <span>{label}</span>
                            </button>
                          )
                        })}
                      </div>
                    </section>

                    <div className={styles.modelSettingsFooter}>
                      {provider.modelSettings?.[modelSettingsId] ? (
                        <button
                          type="button"
                          className={styles.ghostBtn}
                          disabled={modelSettingsSaving}
                          onClick={() => void handleResetModelSettings()}
                        >
                          恢复默认
                        </button>
                      ) : (
                        <span />
                      )}
                      <span className={styles.modelSettingsHint}>留空字段使用插件默认值</span>
                    </div>
                  </div>
                </Dialog.Content>
              </Dialog.Portal>
            </Dialog.Root>
          ) : null}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}

function ModelMenu({
  x,
  y,
  modelId,
  selected,
  onCopy,
  onToggle,
  onSettings,
  onClose,
}: {
  x: number
  y: number
  modelId: string
  selected: boolean
  onCopy: () => void
  onToggle: () => void
  onSettings: () => void
  onClose: () => void
}) {
  const menuRef = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ left: x, top: y })

  useLayoutEffect(() => {
    const menu = menuRef.current
    if (!menu) return
    const rect = menu.getBoundingClientRect()
    const pad = 8
    setPos({
      left: Math.round(Math.min(Math.max(pad, x), window.innerWidth - rect.width - pad)),
      top: Math.round(Math.min(Math.max(pad, y), window.innerHeight - rect.height - pad)),
    })
  }, [x, y, modelId])

  useEffect(() => {
    menuRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')?.focus({
      preventScroll: true,
    })
    const onPointerDown = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node | null)) onClose()
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      onClose()
    }
    const dismiss = () => onClose()
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('scroll', dismiss, true)
    window.addEventListener('resize', dismiss)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('scroll', dismiss, true)
      window.removeEventListener('resize', dismiss)
    }
  }, [onClose])

  return (
    <div
      ref={menuRef}
      className={styles.contextMenu}
      role="menu"
      aria-label={`模型 ${modelId} 操作`}
      style={{ left: pos.left, top: pos.top }}
      onContextMenu={(event) => event.preventDefault()}
    >
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onCopy}>
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>复制模型 ID</span>
      </button>
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onToggle}>
        {selected ? (
          <X size={14} strokeWidth={1.8} aria-hidden="true" />
        ) : (
          <Check size={14} strokeWidth={1.8} aria-hidden="true" />
        )}
        <span>{selected ? '取消选择此模型' : '选择此模型'}</span>
      </button>
      <div className={styles.ctxSep} role="separator" />
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onSettings}>
        <SlidersHorizontal size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>模型设置</span>
      </button>
    </div>
  )
}

function ModelChip({
  model,
  settings,
  selected,
  onToggle,
  onContextMenu,
}: {
  model: PluginProviderModel
  settings?: PluginProviderModelSettings
  selected: boolean
  onToggle: () => void
  onContextMenu: (event: ReactMouseEvent<HTMLButtonElement>) => void
}) {
  const contextValue =
    settings?.contextWindow ?? (model.context > 0 ? model.context : (lookupModelsDev(model.id)?.context ?? 0))
  const context = formatContext(contextValue)
  const rate = model.rate ?? 0
  return (
    <button
      type="button"
      className={styles.modelChip}
      data-selected={selected}
      aria-pressed={selected}
      aria-haspopup="menu"
      title={model.id}
      onClick={onToggle}
      onContextMenu={onContextMenu}
    >
      <span className={styles.modelCheck}>
        {selected ? <Check size={10} strokeWidth={2.7} aria-hidden="true" /> : null}
      </span>
      <span className={styles.modelName}>{model.name || model.id}</span>
      {model.free ? <span className={styles.badgeFree}>免费</span> : null}
      {!model.free && rate > 0 ? (
        <span className={styles.badgeRate}>{formatNumber(rate)}x</span>
      ) : null}
      {context ? <span className={styles.badgeMuted}>{context}</span> : null}
    </button>
  )
}
