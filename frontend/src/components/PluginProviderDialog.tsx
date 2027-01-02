import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from 'react'
import {
  Activity,
  Check,
  CheckCircle2,
  ChevronDown,
  ExternalLink,
  LoaderCircle,
  LogIn,
  LogOut,
  Plus,
  Plug,
  RefreshCw,
  Search,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  TriangleAlert,
  UserRound,
  X,
} from 'lucide-react'
import {
  checkinPluginProvider,
  fetchPluginProviderUsage,
  openProviderClaimWindow,
  refreshPluginProviders,
  runPluginProviderAction,
  setPluginProviderAutoCheckin,
  signOutPluginProvider,
  testPluginProviderModel,
  updatePluginProviderAdvanced,
  updatePluginProviderModelSettings,
  updatePluginProviderModels,
  type ClientIdentity,
  type PluginProviderAccount,
  type PluginProviderCheckinRecord,
  type PluginProviderInfo,
  type PluginProviderModel,
  type PluginProviderModelSettings,
  type PluginProvidersCatalog,
  type PluginProviderUsage,
  type PluginProviderUsageAction,
} from '@/api/client'
import { PluginIcon } from '@/components/PluginIcon'
import { ModelContextMenu } from '@/components/ModelContextMenu'
import {
  Button,
  Dialog,
  DialogBody,
  DialogFooter,
  DialogHeader,
  DialogIcon,
  Input,
  Select,
  Switch,
  Tooltip,
  useToast,
} from '@/ui'
import { CLIENT_IDENTITY_OPTIONS } from '@/constants/clientIdentity'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import type { Protocol } from '@/types'
import { ProviderAdvancedFields } from '@/components/ProviderAdvancedFields'
import { groupModelsByKindAndMaker, modelGroupFor } from '@/utils/modelGroups'
import {
  collectExtraBody,
  collectHeaders,
  formatExtraBody,
  rowsFromHeaders,
  type HeaderRow,
} from '@/utils/providerAdvanced'
import { lookupModelsDev } from '@/utils/modelsDev'
import { copyText } from '@/utils/clipboard'
import { errorText } from '@/utils/errors'
import { openExternalUrl } from '@/api/http'
import {
  MODEL_CAPABILITIES,
  MODEL_INPUT_TYPES,
  MODEL_REASONING_EFFORTS,
  buildModelSettings,
  draftFromPluginModel,
  type ModelSettingsDraft,
  type ModelSettingsMultiField,
  type ModelSettingsNumberField,
} from '@/utils/modelSettings'
import {
  checkinCopy,
  checkinSummary,
  clearPluginProviderUsageCache,
  formatContext,
  formatNumber,
  formatReset,
  formatUntil,
  getPluginProviderUsageCache,
  isCheckinDone,
  isPluginProviderUsageFresh,
  localizedActionLabel,
  localizedActionMessage,
  localizedUnit,
  localizedWindowName,
  notifyCatalogCheckin,
  providerAccountTitle,
  providerSignInExpired,
  setPluginProviderUsageCache,
  signInExpiredError,
  usageDisplay,
  usagePercent,
} from '@/utils/pluginProvider'
import { providerIconValue } from '@/utils/pluginIcons'
import styles from './PluginProviderDialog.module.css'
import providerStyles from './ProviderDialog.module.css'

interface PluginProviderDialogProps {
  provider: PluginProviderInfo | null
  open: boolean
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

const MODEL_IDENTITY_INHERIT = 'inherit'

const PLUGIN_PROTOCOL_CHOICES: Array<{
  value: Protocol
  api: 'chat' | 'responses' | 'anthropic'
}> = [
  { value: 'openai', api: 'chat' },
  { value: 'responses', api: 'responses' },
  { value: 'anthropic', api: 'anthropic' },
]

function pluginProtocolLabel(protocol: string): string {
  if (protocol === 'chat') return 'OpenAI Chat'
  if (protocol === 'responses') return 'Responses'
  if (protocol === 'anthropic') return 'Anthropic'
  return protocol
}

function pluginProtocolShortLabel(protocol: string): string {
  if (protocol === 'chat') return 'Chat'
  if (protocol === 'responses') return 'Responses'
  if (protocol === 'anthropic') return 'Anthropic'
  return protocol
}

function formatCreditRate(value: number): string {
  if (!Number.isFinite(value)) return '0×'
  const num = value < 0.001 ? '<0.001' : String(Number(value.toFixed(3)))
  return `${num}×`
}

type TestState =
  | { state: 'testing' }
  | { state: 'ok'; latencyMs: number }
  | { state: 'fail'; error?: string }

const TEST_CONCURRENCY = 3
const TEST_LIMIT = 20

async function runPool<T>(
  items: T[],
  limit: number,
  worker: (item: T) => Promise<void>,
): Promise<void> {
  let cursor = 0
  const count = Math.min(limit, items.length)
  await Promise.all(
    Array.from({ length: count }, async () => {
      while (cursor < items.length) {
        const item = items[cursor]
        cursor += 1
        if (item !== undefined) await worker(item)
      }
    }),
  )
}

export function PluginProviderDialog({
  provider,
  open,
  onClose,
  onCatalog,
  onChanged,
  onAddAccount,
  usageRefreshSeed,
}: PluginProviderDialogProps) {
  const { showToast } = useToast()
  const providerId = provider?.id ?? null
  const [selectedModels, setSelectedModels] = useState<Set<string>>(new Set())
  const [extraModels, setExtraModels] = useState<string[]>([])
  const [manualModel, setManualModel] = useState('')
  const [autoCheckin, setAutoCheckin] = useState(false)
  const [modelQuery, setModelQuery] = useState('')
  const [contextMenu, setContextMenu] = useState<ModelMenuState | null>(null)
  const [testStates, setTestStates] = useState<Record<string, TestState>>({})
  const activeTestsRef = useRef<Set<string>>(new Set())
  const [modelSettingsId, setModelSettingsId] = useState<string | null>(null)
  const [modelSettingsDraft, setModelSettingsDraft] = useState<ModelSettingsDraft | null>(null)
  const [modelSettingsInitial, setModelSettingsInitial] = useState<ModelSettingsDraft | null>(null)
  const [modelMappingRows, setModelMappingRows] = useState<Array<{ key: number; alias: string }>>([])
  const [modelSettingsSaving, setModelSettingsSaving] = useState(false)
  const [usage, setUsage] = useState<Record<string, UsageState>>({})
  const [busy, setBusy] = useState<string | null>(null)
  const [clientIdentity, setClientIdentity] = useState<ClientIdentity>('passthrough')
  const [headersRows, setHeadersRows] = useState<HeaderRow[]>([])
  const [extraBodyText, setExtraBodyText] = useState('')
  const [advancedOpen, setAdvancedOpen] = useState(false)
  const [advancedInitial, setAdvancedInitial] = useState<string | null>(null)
  const nextRowKey = useRef(0)
  const usageRunRef = useRef(0)
  const usagePollCountsRef = useRef<Record<string, number>>({})

  const accountSignature = (provider?.accounts ?? []).map((account) => account.key).join('|')
  const modelsSignature = `${(provider?.models ?? [])
    .map((model) => `${model.id}:${model.selected === false ? 0 : 1}`)
    .join('|')}|extras:${(provider?.extraModels ?? []).join('|')}`

  const savedAdvancedSignature = useMemo(
    () =>
      JSON.stringify({
        clientIdentity: provider?.clientIdentity ?? 'passthrough',
        headers: Object.entries(provider?.headers ?? {}).sort(([a], [b]) => a.localeCompare(b)),
        extraBody: Object.fromEntries(
          Object.entries(provider?.extraBody ?? {}).sort(([a], [b]) => a.localeCompare(b)),
        ),
      }),
    [provider?.clientIdentity, provider?.headers, provider?.extraBody],
  )

  // Reset advanced drafts on open / provider switch and after saved values change.
  useEffect(() => {
    if (!provider) return
    const rows = rowsFromHeaders(provider.headers, () => nextRowKey.current++)
    const identity = provider.clientIdentity ?? 'passthrough'
    const extraText = formatExtraBody(provider.extraBody)
    setClientIdentity(identity)
    setHeadersRows(rows)
    setExtraBodyText(extraText)
    setAdvancedInitial(
      JSON.stringify({
        clientIdentity: identity,
        headers: rows.map((row) => [row.name, row.value]),
        extraBodyText: extraText,
      }),
    )
    setAdvancedOpen(false)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, open, savedAdvancedSignature])

  // Reset drafts only when another provider is opened.
  useEffect(() => {
    if (!provider) return
    setSelectedModels(
      new Set(provider.models.filter((model) => model.selected !== false).map((model) => model.id)),
    )
    setExtraModels(provider.extraModels ?? [])
    setManualModel('')
    setAutoCheckin(Boolean(provider.autoCheckin))
    setModelQuery('')
    setContextMenu(null)
    activeTestsRef.current.clear()
    setTestStates({})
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
    setExtraModels(provider.extraModels ?? [])
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [modelsSignature])

  useEffect(() => {
    if (!provider) return
    setAutoCheckin(Boolean(provider.autoCheckin))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, provider?.autoCheckin])

  const loadUsageForAccount = useCallback(
    async (
      pid: string,
      accountKey: string,
      run: number,
      options?: { force?: boolean; silent?: boolean },
    ) => {
      const cached = getPluginProviderUsageCache(pid, accountKey)
      if (!options?.force && cached && isPluginProviderUsageFresh(cached)) {
        setUsage((prev) => ({
          ...prev,
          [accountKey]: { loading: false, data: cached.data, error: null },
        }))
        return
      }
      if (!options?.silent) {
        setUsage((prev) => ({
          ...prev,
          [accountKey]: {
            loading: true,
            data: prev[accountKey]?.data ?? cached?.data ?? null,
            error: null,
          },
        }))
      }
      try {
        const data = await fetchPluginProviderUsage(pid, accountKey)
        if (run !== usageRunRef.current) return
        setPluginProviderUsageCache(pid, accountKey, data)
        if (!data.notRead) delete usagePollCountsRef.current[accountKey]
        setUsage((prev) => ({
          ...prev,
          [accountKey]: { loading: false, data, error: null },
        }))
      } catch (err) {
        if (run !== usageRunRef.current) return
        if (options?.silent) return
        setUsage((prev) => ({
          ...prev,
          [accountKey]: {
            loading: false,
            data: prev[accountKey]?.data ?? cached?.data ?? null,
            error: errorText(err),
          },
        }))
      }
    },
    [],
  )

  useEffect(() => {
    const run = ++usageRunRef.current
    usagePollCountsRef.current = {}
    if (!provider || !provider.usage) {
      setUsage({})
      return
    }
    const accounts = provider.accounts
    if (accounts.length === 0) {
      clearPluginProviderUsageCache(provider.id)
      setUsage({})
      return
    }
    const now = Date.now()
    const initial: Record<string, UsageState> = {}
    for (const account of accounts) {
      const cached = getPluginProviderUsageCache(provider.id, account.key)
      const fresh = cached ? isPluginProviderUsageFresh(cached, now) : false
      initial[account.key] = {
        loading: !cached || !fresh,
        data: cached?.data ?? null,
        error: null,
      }
    }
    setUsage(initial)
    for (const account of accounts) {
      const cached = getPluginProviderUsageCache(provider.id, account.key)
      if (cached && isPluginProviderUsageFresh(cached, now)) continue
      void loadUsageForAccount(provider.id, account.key, run)
    }
    return () => {
      usageRunRef.current += 1
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, accountSignature, provider?.usage, loadUsageForAccount, usageRefreshSeed])

  // 引擎在后台唤醒账号并读取额度时先返回 notRead，此处静默轮询直到额度就绪（最多约 2 分钟）。
  useEffect(() => {
    if (!open || !provider?.usage) return
    const pending = provider.accounts.filter((account) => {
      const state = usage[account.key]
      return Boolean(state?.data?.notRead) && !state?.loading && !state?.error
    })
    if (pending.length === 0) return
    const pid = provider.id
    const timers = pending
      .map((account) => {
        const attempts = usagePollCountsRef.current[account.key] ?? 0
        if (attempts >= 24) return null
        return window.setTimeout(() => {
          usagePollCountsRef.current[account.key] = attempts + 1
          void loadUsageForAccount(pid, account.key, usageRunRef.current, {
            force: true,
            silent: true,
          })
        }, 5000)
      })
      .filter((timer): timer is number => timer !== null)
    return () => {
      for (const timer of timers) window.clearTimeout(timer)
    }
  }, [open, provider, loadUsageForAccount, usage])

  const models = provider?.models ?? []
  const selectedModelsFromProvider = useMemo(
    () => new Set(models.filter((model) => model.selected !== false).map((model) => model.id)),
    [models],
  )
  const modelsDirty =
    selectedModels.size !== selectedModelsFromProvider.size ||
    [...selectedModels].some((id) => !selectedModelsFromProvider.has(id))
  const advancedSnapshot = JSON.stringify({
    clientIdentity,
    headers: headersRows.map((row) => [row.name, row.value]),
    extraBodyText,
  })
  const advancedDirty = advancedInitial !== null && advancedSnapshot !== advancedInitial
  const savedExtraModels = provider?.extraModels ?? []
  const extrasDirty =
    extraModels.length !== savedExtraModels.length ||
    extraModels.some((id, index) => id !== savedExtraModels[index])
  const dirty = modelsDirty || extrasDirty || advancedDirty
  const pendingCheckinCount =
    provider?.accounts.filter((account) => !isCheckinDone(account.checkinRecord)).length ?? 0
  const allSelectedTesting =
    selectedModels.size > 0 &&
    [...selectedModels].every((id) => testStates[id]?.state === 'testing')

  if (!provider || !open) {
    return null
  }

  const availableModels: PluginProviderModel[] = (() => {
    const seen = new Set<string>()
    const result: PluginProviderModel[] = []
    for (const model of models) {
      if (seen.has(model.id)) continue
      seen.add(model.id)
      result.push(model)
    }
    for (const raw of extraModels) {
      const id = raw.trim()
      if (!id || seen.has(id)) continue
      seen.add(id)
      result.push({
        id,
        name: id,
        npm: provider.npm,
        url: provider.api,
        apiId: id,
        context: 0,
        output: 0,
        reasoning: false,
        image: false,
        inputs: ['text'],
        variants: [],
        selected: false,
        free: false,
        rate: 0,
        tag: '',
        protocol: 'chat',
      })
    }
    return result
  })()
  const filteredModels = availableModels.filter((model) => {
    const keyword = modelQuery.trim().toLowerCase()
    if (!keyword) return true
    return `${model.name}\n${model.id}\n${model.tag}`.toLowerCase().includes(keyword)
  })
  const modelSections = groupModelsByKindAndMaker(filteredModels)
  const testingAny = Object.values(testStates).some((state) => state.state === 'testing')
  const providerProtocols = new Set<string>()
  for (const model of models) {
    if (model.protocol) providerProtocols.add(model.protocol)
  }
  for (const settings of Object.values(provider.modelSettings ?? {})) {
    if (settings.protocol) providerProtocols.add(settings.protocol)
  }
  const providerClientIdentityLabel =
    CLIENT_IDENTITY_OPTIONS.find((option) => option.value === clientIdentity)?.label ??
    '透传调用方'
  const checkinText = checkinCopy(provider.id)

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
    const ok = await copyText(`${provider.id}/${modelId}`)
    showToast(ok ? 'success' : 'error', ok ? '已复制模型 ID' : '复制模型 ID 失败')
  }

  const runModelTests = async (targets: string[], single: boolean) => {
    const requested = targets.map((id) => id.trim()).filter(Boolean)
    if (requested.length === 0) {
      showToast('warn', '请先选择至少一个模型')
      return
    }
    const unsaved = requested.find((id) => !models.some((model) => model.id === id))
    if (unsaved) {
      showToast('warn', `模型 ${unsaved} 尚未保存，请先保存后再测试`)
      return
    }
    const modelsToTest = requested.filter((id) => !activeTestsRef.current.has(id))
    if (modelsToTest.length === 0) {
      showToast(
        'info',
        single && requested[0] ? `模型 ${requested[0]} 正在测试中` : '所选模型正在测试中',
      )
      return
    }
    if (modelsToTest.length > TEST_LIMIT) {
      showToast('error', `单次最多测试 ${TEST_LIMIT} 个模型，当前已选 ${modelsToTest.length} 个`)
      return
    }
    for (const id of modelsToTest) activeTestsRef.current.add(id)
    setTestStates((prev) => {
      const next = { ...prev }
      for (const id of modelsToTest) next[id] = { state: 'testing' }
      return next
    })

    let okCount = 0
    let singleLatency: number | undefined
    const failures: Array<{ model: string; error: string }> = []
    await runPool(modelsToTest, TEST_CONCURRENCY, async (id) => {
      try {
        const result = await testPluginProviderModel(provider.id, id)
        if (result.ok) {
          okCount += 1
          if (single) singleLatency = result.latencyMs
          setTestStates((prev) => ({
            ...prev,
            [id]: { state: 'ok', latencyMs: result.latencyMs },
          }))
        } else {
          const message = result.error ?? '无响应'
          failures.push({ model: id, error: message })
          setTestStates((prev) => ({ ...prev, [id]: { state: 'fail', error: message } }))
        }
      } catch (err) {
        const message = errorText(err)
        failures.push({ model: id, error: message })
        setTestStates((prev) => ({ ...prev, [id]: { state: 'fail', error: message } }))
      } finally {
        activeTestsRef.current.delete(id)
      }
    })

    if (single) {
      const model = modelsToTest[0] ?? ''
      const failure = failures[0]
      if (failure) {
        showToast('error', `测试模型 ${model} 失败：${failure.error}`)
      } else {
        showToast('success', `${model} 测试通过（${singleLatency ?? 0} ms）`)
      }
    } else {
      const failed = failures.length
      showToast(
        failed === 0 ? 'success' : 'error',
        failed === 0
          ? `测试模型完成：${modelsToTest.length} 个全部可用`
          : `测试模型完成：${okCount} 个可用，${failed} 个失败`,
      )
    }
  }

  const openModelSettings = (modelId: string) => {
    const model = availableModels.find((item) => item.id === modelId)
    if (!model) return
    if (!models.some((item) => item.id === modelId)) {
      setContextMenu(null)
      showToast('warn', '请先保存模型后再配置模型高级设置')
      return
    }
    const saved = provider.modelSettings?.[modelId]
    const initial = draftFromPluginModel(model, saved)
    setContextMenu(null)
    setModelSettingsId(modelId)
    setModelSettingsDraft(initial)
    setModelSettingsInitial(initial)
    setModelMappingRows((saved?.aliases ?? []).map((alias) => ({ key: nextRowKey.current++, alias })))
  }

  const addModelMapping = () => {
    if (!modelSettingsId) return
    const key = nextRowKey.current++
    setModelMappingRows((rows) => [...rows, { key, alias: '' }])
    window.requestAnimationFrame(() =>
      document.getElementById(`plugin-mapping-alias-${key}`)?.focus(),
    )
  }

  const updateModelMapping = (key: number, alias: string) => {
    setModelMappingRows((rows) =>
      rows.map((row) => (row.key === key ? { ...row, alias } : row)),
    )
  }

  const removeModelMapping = (key: number) => {
    setModelMappingRows((rows) => rows.filter((row) => row.key !== key))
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
    const cleanedAliases: string[] = []
    for (const row of modelMappingRows) {
      const alias = row.alias.trim()
      if (!alias) continue
      if (cleanedAliases.includes(alias)) {
        showToast('error', `模型映射别名「${alias}」重复`)
        return
      }
      cleanedAliases.push(alias)
    }
    const savedAliases = (provider.modelSettings?.[modelSettingsId]?.aliases ?? [])
      .map((alias) => alias.trim())
      .filter(Boolean)
      .sort()
    const aliasesChanged =
      JSON.stringify([...cleanedAliases].sort()) !== JSON.stringify(savedAliases)
    const draftUnchanged =
      modelSettingsInitial &&
      JSON.stringify(modelSettingsInitial) === JSON.stringify(modelSettingsDraft)
    if (draftUnchanged && !aliasesChanged) {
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
      const pluginProtocol: PluginProviderModelSettings['protocol'] =
        built.value.protocol === 'openai'
          ? 'chat'
          : built.value.protocol === 'responses' || built.value.protocol === 'anthropic'
            ? built.value.protocol
            : null
      const payload: PluginProviderModelSettings = {
        ...built.value,
        protocol: pluginProtocol,
        aliases: cleanedAliases,
      }
      const next = await updatePluginProviderModelSettings(
        provider.id,
        modelSettingsId,
        payload,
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

  const addManualModel = () => {
    const id = manualModel.trim()
    if (!id) {
      showToast('warn', '请输入模型 ID')
      return
    }
    if (selectedModels.has(id)) {
      showToast('info', '模型已在列表中')
      return
    }
    if (!availableModels.some((model) => model.id === id)) {
      setExtraModels((prev) => (prev.includes(id) ? prev : [...prev, id]))
    }
    setSelectedModels((prev) => new Set(prev).add(id))
    setManualModel('')
    showToast('success', `已添加 ${id}`)
  }

  const selectAllModels = () => {
    if (availableModels.length === 0) {
      showToast('warn', '请先获取模型')
      return
    }
    setSelectedModels(new Set(availableModels.map((model) => model.id)))
    showToast('info', `已选择全部 ${availableModels.length} 个模型`)
  }

  const clearModels = () => {
    setSelectedModels(new Set())
  }

  const handleAutoCheckinChange = async () => {
    if (busy || !provider) return
    const nextValue = !autoCheckin
    setAutoCheckin(nextValue)
    setBusy('auto-checkin')
    try {
      const next = await setPluginProviderAutoCheckin(provider.id, nextValue)
      onCatalog(next)
    } catch (err) {
      setAutoCheckin(!nextValue)
      setBusy(null)
      showToast(
        'error',
        `${nextValue ? '开启' : '关闭'} ${provider.name} ${checkinText.auto}失败：${errorText(err)}`,
      )
      return
    }
    if (!nextValue) {
      setBusy(null)
      showToast('success', `已关闭并保存 ${provider.name} ${checkinText.auto}`)
      return
    }
    if (pendingCheckinCount === 0) {
      setBusy(null)
      showToast(
        'success',
        provider.accounts.length > 0
          ? `已开启并保存 ${provider.name} ${checkinText.auto}，${checkinText.todayDone}`
          : `已开启并保存 ${provider.name} ${checkinText.auto}`,
      )
      return
    }
    try {
      const next = await checkinPluginProvider(provider.id)
      onCatalog(next)
      const updated = next.providers.find((item) => item.id === provider.id)
      const records = (updated?.accounts ?? [])
        .map((account) => account.checkinRecord)
        .filter((record): record is PluginProviderCheckinRecord => Boolean(record))
      const failed = records.filter((record) => record.outcome === 'failed').length
      const claimed = records.filter((record) => record.outcome === 'claimed').length
      const done = records.filter((record) => record.outcome === 'done').length
      const inactive = records.filter((record) => record.outcome === 'inactive').length
      const other = records.length - failed - claimed - done - inactive
      const extras = `${inactive > 0 ? `，${inactive} 个无可领取活动` : ''}${other > 0 ? `，${other} 个需处理` : ''}`
      if (failed > 0) {
        showToast(
          'error',
          `已开启并保存 ${provider.name} ${checkinText.auto}，今日${checkinText.verb}：${claimed} 个成功，${done} 个已${checkinText.verb}${extras}，${failed} 个失败`,
        )
      } else {
        showToast(
          'success',
          `已开启并保存 ${provider.name} ${checkinText.auto}，今日${checkinText.verb}：${claimed} 个成功，${done} 个已${checkinText.verb}${extras}`,
        )
      }
      if (provider.usage) {
        for (const account of updated?.accounts ?? []) {
          void loadUsageForAccount(provider.id, account.key, usageRunRef.current, { force: true })
        }
      }
    } catch (err) {
      showToast(
        'error',
        `已开启并保存 ${provider.name} ${checkinText.auto}，但今日${checkinText.verb}失败：${errorText(err)}`,
      )
    } finally {
      setBusy(null)
    }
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
        setExtraModels(updated.extraModels ?? [])
      }
      activeTestsRef.current.clear()
      setTestStates({})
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
      clearPluginProviderUsageCache(provider.id, account.key)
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
    usagePollCountsRef.current[accountKey] = 0
    setBusy(busyKey)
    try {
      await loadUsageForAccount(provider.id, accountKey, usageRunRef.current, { force: true })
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
        notifyCatalogCheckin(showToast, provider.name, account?.checkinRecord, true, provider.id)
        if (provider.usage) {
          void loadUsageForAccount(provider.id, accountKey, usageRunRef.current, { force: true })
        }
      } else {
        const records = (updated?.accounts ?? [])
          .map((account) => account.checkinRecord)
          .filter((record): record is PluginProviderCheckinRecord => Boolean(record))
        const failed = records.filter((record) => record.outcome === 'failed').length
        const claimed = records.filter((record) => record.outcome === 'claimed').length
        const done = records.filter((record) => record.outcome === 'done').length
        const inactive = records.filter((record) => record.outcome === 'inactive').length
        const other = records.length - failed - claimed - done - inactive
        const extras = `${inactive > 0 ? `，${inactive} 个无可领取活动` : ''}${other > 0 ? `，${other} 个需处理` : ''}`
        if (records.length === 0) {
          showToast('info', `${provider.name} 未返回${checkinText.verb}结果`)
        } else if (failed > 0) {
          showToast(
            'error',
            `${checkinText.action}完成：${claimed} 个成功，${done} 个已${checkinText.verb}${extras}，${failed} 个失败`,
          )
        } else {
          showToast(
            'success',
            `${checkinText.action}完成：${claimed} 个成功，${done} 个已${checkinText.verb}${extras}`,
          )
        }
        if (provider.usage) {
          for (const account of updated?.accounts ?? []) {
            void loadUsageForAccount(provider.id, account.key, usageRunRef.current, { force: true })
          }
        }
      }
    } catch (err) {
      showToast('error', `${checkinText.action}失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleUsageAction = async (
    account: PluginProviderAccount,
    action: PluginProviderUsageAction,
  ) => {
    if (busy || !provider) return
    setBusy(`action:${account.key}:${action.id}`)
    const label = localizedActionLabel(action)
    try {
      const result = await runPluginProviderAction(provider.id, account.key, action.id)
      let opened = false
      let openedInApp = false
      if (result.url) {
        openedInApp = await openProviderClaimWindow(
          provider.id,
          account.key,
          result.url,
          `${provider.name} · ${label}`,
        )
        if (!openedInApp) {
          await openExternalUrl(result.url)
        }
        opened = true
      }
      const message = localizedActionMessage(result)
      if (openedInApp) {
        showToast('info', `已打开 ${provider.name} 领取页，完成页面领取后返回即可`)
      } else if (message) {
        showToast(opened ? 'success' : 'info', message)
      } else if (opened) {
        showToast('success', `已打开 ${provider.name} 页面`)
      } else {
        showToast('success', `${label}已完成`)
      }
    } catch (err) {
      showToast('error', `${label}失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleSave = async () => {
    if (busy || !dirty) return
    let advancedPayload: {
      headers: Record<string, string>
      extraBody: Record<string, unknown>
      clientIdentity: ClientIdentity
    } | null = null
    if (advancedDirty) {
      const headersResult = collectHeaders(headersRows)
      if (!headersResult.ok) {
        showToast('error', headersResult.error)
        return
      }
      const extraResult = collectExtraBody(extraBodyText)
      if (!extraResult.ok) {
        showToast('error', extraResult.error)
        return
      }
      advancedPayload = {
        headers: headersResult.value,
        extraBody: extraResult.value,
        clientIdentity,
      }
    }
    setBusy('save')
    try {
      let latestCatalog: PluginProvidersCatalog | null = null
      let latestProvider = provider
      if (modelsDirty || extrasDirty) {
        const chosen = availableModels
          .filter((model) => selectedModels.has(model.id))
          .map((model) => model.id)
        latestCatalog = await updatePluginProviderModels(provider.id, chosen, extraModels)
        latestProvider = latestCatalog.providers.find((item) => item.id === provider.id) ?? latestProvider
        onCatalog(latestCatalog)
      }
      if (advancedPayload) {
        latestCatalog = await updatePluginProviderAdvanced(provider.id, advancedPayload)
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
  const signInExpired = providerSignInExpired(provider)
  const website = provider.website.trim()

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
      size="xl"
      onEscapeKeyDown={(event) => {
        if (contextMenu) {
          event.preventDefault()
          setContextMenu(null)
        }
      }}
    >
      <DialogHeader
        title={
          <>
            {provider.name}
            <code className={styles.idChip}>{provider.id}</code>
            {signedIn ? (
              <span className={styles.signedTag}>
                <ShieldCheck size={11} strokeWidth={2} aria-hidden="true" />
                已登录 {provider.accounts.length} 个账号
              </span>
            ) : (
              <span className={styles.unsignedTag}>未登录</span>
            )}
            {signInExpired ? <span className={styles.expiredTag}>登录已过期</span> : null}
          </>
        }
        subtitle={
          <>
            <span className={styles.apiUrl} title={provider.api}>
              {provider.api || '订阅供应商'}
            </span>
            {website ? (
              <a
                className={styles.websiteLink}
                href={website}
                target="_blank"
                rel="noreferrer"
                onClick={(event) => {
                  event.preventDefault()
                  void openExternalUrl(website).catch((err) => {
                    showToast('error', `打开外部链接失败：${errorText(err)}`)
                  })
                }}
              >
                {website.replace(/^https:\/\//, '')}
                <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
              </a>
            ) : null}
          </>
        }
        subtitleClassName={styles.subTitle}
        leading={
          <DialogIcon>
            <PluginIcon
              icon={providerIconValue(provider)}
              size={20}
              fallback={<Plug size={19} strokeWidth={1.8} aria-hidden="true" />}
            />
          </DialogIcon>
        }
      />

      <DialogBody className={styles.body}>
            <section className={styles.section}>
              <div className={styles.sectionHead}>
                <div className={styles.sectionTitleRow}>
                  <span className={styles.sectionTitle}>账号</span>
                  {provider.checkin ? (
                    <span className={styles.autoCheckin}>
                      <span>{checkinText.auto}</span>
                      <Switch
                        checked={autoCheckin}
                        disabled={busy !== null}
                        onChange={() => void handleAutoCheckinChange()}
                        label={checkinText.auto}
                      />
                    </span>
                  ) : null}
                </div>
                <div className={styles.sectionActions}>
                  {provider.checkin && provider.accounts.length > 1 && pendingCheckinCount > 0 ? (
                    <Button
                      type="button"
                       variant="secondary" size="xs"
                      disabled={busy !== null}
                      onClick={() => void handleCheckin()}
                    >
                      {busy === 'checkin:all' ? (
                        <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                      ) : (
                        <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                      )}
                      {checkinText.all}
                    </Button>
                  ) : null}
                  {provider.methods.length > 0 ? (
                    <Button
                      type="button"
                       variant="soft" size="xs"
                      disabled={busy !== null}
                      onClick={() => onAddAccount(provider)}
                    >
                      <LogIn size={12} strokeWidth={2} aria-hidden="true" />
                      {signedIn ? '添加账号' : '登录'}
                    </Button>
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
                    const usageActions = usageState?.data?.actions ?? []
                    const record = account.checkinRecord
                    const summary = record ? checkinSummary(record, provider.id) : null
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
                              <Button
                                type="button"
                                 variant="secondary" size="xs"
                                disabled={busy !== null}
                                onClick={() => void handleCheckin(account.key)}
                              >
                                {checkinBusy ? (
                                  <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                ) : (
                                  <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                                )}
                                {summary?.tone === 'error' ? checkinText.retry : checkinText.action}
                              </Button>
                            ) : null}
                            {signInExpired && provider.methods.length > 0 ? (
                              <Button
                                type="button"
                                 variant="soft" size="xs"
                                disabled={busy !== null}
                                onClick={() => onAddAccount(provider)}
                              >
                                <LogIn size={12} strokeWidth={2} aria-hidden="true" />
                                重新登录
                              </Button>
                            ) : null}
                            {provider.usage ? (
                              <Button
                                type="button"
                                 variant="secondary" size="xs" iconOnly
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
                              </Button>
                            ) : null}
                            <Button
                              type="button"
                               variant="danger-soft" size="xs"
                              disabled={busy !== null}
                              onClick={() => void handleSignOut(account)}
                            >
                              {busy === `signout:${account.key}` ? (
                                <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                              ) : (
                                <LogOut size={12} strokeWidth={1.9} aria-hidden="true" />
                              )}
                              退出
                            </Button>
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
                                  <div className={styles.usageLoading}>
                                    <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                    <span>暂未读取到额度，正在唤醒账号获取…</span>
                                  </div>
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

                        {(record && summary) || provider.checkin || usageActions.length > 0 ? (
                          <div className={styles.checkinRow}>
                            {record && summary ? (
                              <div
                                className={styles.checkinLine}
                                data-tone={summary.tone}
                                title={record.message || undefined}
                              >
                                <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                                <span>{summary.label}</span>
                              </div>
                            ) : provider.checkin ? (
                              <div className={styles.checkinLine} data-tone="muted">
                                <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                                <span>{checkinText.pending}</span>
                              </div>
                            ) : (
                              <span />
                            )}
                            {usageActions.length > 0 ? (
                              <div className={styles.checkinActions}>
                                {usageActions.map((action) => {
                                  const actionBusy = busy === `action:${account.key}:${action.id}`
                                  return (
                                    <Button
                                      key={action.id}
                                      type="button"
                                      variant="soft"
                                      size="xs"
                                      disabled={busy !== null}
                                      onClick={() => void handleUsageAction(account, action)}
                                    >
                                      {actionBusy ? (
                                        <LoaderCircle
                                          size={12}
                                          className={styles.spin}
                                          aria-hidden="true"
                                        />
                                      ) : (
                                        <ExternalLink
                                          size={12}
                                          strokeWidth={1.9}
                                          aria-hidden="true"
                                        />
                                      )}
                                      {localizedActionLabel(action)}
                                    </Button>
                                  )
                                })}
                              </div>
                            ) : null}
                          </div>
                        ) : null}
                      </article>
                    )
                  })}
                </div>
              )}
            </section>

            <section className={providerStyles.formSection}>
              <div className={providerStyles.sectionHead}>
                <div className={providerStyles.sectionTitleGroup}>
                  <h3 className={providerStyles.sectionTitle}>模型</h3>
                  <span className={providerStyles.countBadge}>{selectedModels.size}</span>
                  <Tooltip
                    text="已选模型会暴露给客户端；也可手动添加模型 ID。右键模型可测试、复制 ID 或打开高级设置。"
                    label="模型说明"
                  />
                  {signInExpired ? (
                    <span className={styles.listError} title={provider.listError || '登录已过期'}>
                      <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
                      登录已过期，请重新登录后重新获取模型
                    </span>
                  ) : provider.listError ? (
                    <span className={styles.listError} title={provider.listError}>
                      <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
                      获取模型列表失败：{provider.listError}
                    </span>
                  ) : null}
                </div>
                <div className={providerStyles.sectionActions}>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    disabled={busy !== null || testingAny}
                    onClick={() => void handleRefreshModels()}
                  >
                    {busy === 'refresh' ? (
                      <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                    ) : (
                      <RefreshCw size={13} aria-hidden="true" />
                    )}
                    {busy === 'refresh' ? '获取中…' : '获取模型'}
                  </Button>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    disabled={busy !== null || allSelectedTesting}
                    onClick={() => void runModelTests([...selectedModels], false)}
                  >
                    {allSelectedTesting ? (
                      <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                    ) : (
                      <Activity size={13} aria-hidden="true" />
                    )}
                    {allSelectedTesting ? '测试中…' : '测试模型'}
                  </Button>
                </div>
              </div>

              <div className={providerStyles.modelPanel}>
                <div className={providerStyles.modelToolbar}>
                  <div className={providerStyles.modelToolbarTitle}>
                    模型列表
                    <span>已选 {selectedModels.size} 个</span>
                  </div>
                  <div className={providerStyles.modelTools}>
                    <Input
                      size="sm"
                      mono
                      wrapperClassName={providerStyles.miniSearch}
                      prefix={<Search size={12} aria-hidden="true" />}
                      value={modelQuery}
                      onChange={(event) => setModelQuery(event.target.value)}
                      placeholder="筛选模型"
                      aria-label="筛选模型"
                      spellCheck={false}
                    />
                    <Button type="button" variant="link" size="sm" onClick={selectAllModels}>
                      全选
                    </Button>
                    <Button type="button" variant="link" size="sm" onClick={clearModels}>
                      清空
                    </Button>
                  </div>
                </div>

                {availableModels.length === 0 ? (
                  <div className={providerStyles.modelEmpty}>
                    <Sparkles size={13} aria-hidden="true" />
                    {signedIn
                      ? '尚未获取模型，点击「获取模型」或手动添加模型 ID'
                      : '登录账号后可查看并选择模型'}
                  </div>
                ) : modelSections.length === 0 ? (
                  <div className={providerStyles.modelEmpty}>
                    <Search size={13} aria-hidden="true" />
                    没有匹配的模型
                  </div>
                ) : (
                  <div className={providerStyles.modelGroups}>
                    {modelSections.map((section) => (
                      <section key={section.kind} className={providerStyles.modelKindSection}>
                        <div className={providerStyles.modelKindHead}>
                          <span className={providerStyles.modelKindLabel}>{section.label}</span>
                          <span className={providerStyles.modelKindCount}>{section.count}</span>
                        </div>
                        <div className={providerStyles.modelFamilyList}>
                          {section.groups.map(([group, groupModels]) => (
                            <div key={group} className={providerStyles.modelGroup}>
                              <span className={providerStyles.modelGroupLabel}>{group}</span>
                              <div className={providerStyles.modelChipRow}>
                                {groupModels.map((model) => (
                                  <ModelChip
                                    key={model.id}
                                    model={model}
                                    settings={provider.modelSettings?.[model.id]}
                                    selected={selectedModels.has(model.id)}
                                    testState={testStates[model.id]}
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

                <div className={providerStyles.modelAddRow}>
                  <Input
                    mono
                    size="sm"
                    wrapperClassName={providerStyles.modelAddInput}
                    prefix={<Plus size={14} aria-hidden="true" />}
                    value={manualModel}
                    onChange={(event) => setManualModel(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') {
                        event.preventDefault()
                        addManualModel()
                      }
                    }}
                    placeholder="手动添加模型 ID，回车确认"
                    autoComplete="off"
                    spellCheck={false}
                  />
                  <Button variant="secondary" size="sm" onClick={addManualModel}>
                    添加
                  </Button>
                </div>
              </div>
            </section>

            <section className={styles.section}>
              <div
                className={providerStyles.advancedToggle}
                role="button"
                tabIndex={0}
                aria-expanded={advancedOpen}
                aria-controls="pluginAdvancedBody"
                onClick={() => setAdvancedOpen((value) => !value)}
                onKeyDown={(event) => {
                  if (event.target !== event.currentTarget) return
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault()
                    setAdvancedOpen((value) => !value)
                  }
                }}
              >
                <div className={styles.sectionTitleRow}>
                  <span className={styles.sectionTitle}>高级设置</span>
                  <Tooltip
                    text="客户端标识、自定义请求头、额外请求体。"
                    label="高级设置说明"
                  />
                </div>
                <ChevronDown
                  size={16}
                  className={providerStyles.advancedChevron}
                  data-open={advancedOpen}
                  aria-hidden="true"
                />
              </div>
              {advancedOpen ? (
                <div id="pluginAdvancedBody">
                  <ProviderAdvancedFields
                    clientIdentity={clientIdentity}
                    onClientIdentityChange={setClientIdentity}
                    headers={headersRows}
                    onAddHeader={() =>
                      setHeadersRows((rows) => [
                        ...rows,
                        { key: nextRowKey.current++, name: '', value: '' },
                      ])
                    }
                    onUpdateHeader={(key, patch) =>
                      setHeadersRows((rows) =>
                        rows.map((row) => (row.key === key ? { ...row, ...patch } : row)),
                      )
                    }
                    onRemoveHeader={(key) =>
                      setHeadersRows((rows) => rows.filter((row) => row.key !== key))
                    }
                    extraBodyText={extraBodyText}
                    onExtraBodyTextChange={setExtraBodyText}
                  />
                </div>
              ) : null}
            </section>
          </DialogBody>

          <DialogFooter>
            <span className={styles.footerHint}>
              {autoCheckin
                ? `${checkinText.auto}已自动保存；模型与高级设置修改后需点击保存`
                : advancedDirty && !modelsDirty && !extrasDirty
                  ? '高级设置保存后生效'
                  : availableModels.length > 0
                    ? '模型选择保存后生效'
                    : ''}
            </span>
            <div className={styles.footerActions}>
              <Button variant="secondary" disabled={busy === 'save'} onClick={onClose}>
                关闭
              </Button>
              <Button
                variant="primary"
                disabled={busy !== null || !dirty}
                title={
                  busy === null && !dirty
                    ? `没有未保存的修改；${checkinText.auto}切换后会自动保存`
                    : undefined
                }
                onClick={() => void handleSave()}
              >
                {busy === 'save' ? (
                  <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                ) : null}
                {busy === 'save' ? '保存中…' : '保存修改'}
              </Button>
            </div>
          </DialogFooter>

          {contextMenu ? (
            <ModelContextMenu
              x={contextMenu.x}
              y={contextMenu.y}
              modelId={contextMenu.modelId}
              testing={testStates[contextMenu.modelId]?.state === 'testing'}
              canTest={
                provider.signedIn &&
                availableModels.some(
                  (model) => model.id === contextMenu.modelId && model.protocol !== '',
                )
              }
              onTest={() => {
                const id = contextMenu.modelId
                setContextMenu(null)
                void runModelTests([id], true)
              }}
              onCopy={() => {
                const id = contextMenu.modelId
                setContextMenu(null)
                void handleCopyModelId(id)
              }}
              onSettings={() => {
                const id = contextMenu.modelId
                openModelSettings(id)
              }}
              onClose={() => setContextMenu(null)}
            />
          ) : null}

          {modelSettingsId && modelSettingsDraft ? (
            <Dialog
              open
              onOpenChange={(nextOpen) => {
                if (!nextOpen && !modelSettingsSaving) setModelSettingsId(null)
              }}
              size="md"
            >
              <DialogHeader
                title="模型高级设置"
                subtitle={`${provider.name} · ${modelSettingsId} · ${modelGroupFor(modelSettingsId)}`}
                leading={
                  <DialogIcon size="sm">
                    <SlidersHorizontal size={16} strokeWidth={1.8} />
                  </DialogIcon>
                }
                closable={false}
                extra={
                  <Button
                    variant="primary"
                    size="sm"
                    disabled={modelSettingsSaving}
                    onClick={() => void handleSaveModelSettings()}
                  >
                    {modelSettingsSaving ? '保存中…' : '完成'}
                  </Button>
                }
              />

                  <DialogBody>
                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>请求协议</span>
                          <Tooltip
                            text="自动：按模型自带的 AI SDK 包推导协议；固定后该模型始终使用所选协议。"
                            label="请求协议说明"
                          />
                        </div>
                      </div>
                      <div className={providerStyles.msChips} role="group" aria-label="请求协议">
                        <button
                          type="button"
                          className={providerStyles.msChoice}
                          data-selected={modelSettingsDraft.protocol === ''}
                          aria-pressed={modelSettingsDraft.protocol === ''}
                          onClick={() =>
                            setModelSettingsDraft((prev) =>
                              prev ? { ...prev, protocol: '' } : prev,
                            )
                          }
                        >
                          自动
                        </button>
                        {PLUGIN_PROTOCOL_CHOICES.map((option) => {
                          const active = modelSettingsDraft.protocol === option.value
                          const available = providerProtocols.has(option.api)
                          return (
                            <button
                              key={option.value}
                              type="button"
                              className={providerStyles.msChoice}
                              data-selected={active}
                              aria-pressed={active}
                              disabled={!available}
                              title={
                                available
                                  ? undefined
                                  : `当前供应商模型目录没有 ${PROTOCOL_LABELS[option.value]} 协议模型`
                              }
                              onClick={() => {
                                if (!available) return
                                setModelSettingsDraft((prev) =>
                                  prev ? { ...prev, protocol: option.value } : prev,
                                )
                              }}
                            >
                              {PROTOCOL_LABELS[option.value]}
                            </button>
                          )
                        })}
                      </div>
                      <p className={providerStyles.msHint}>
                        {providerProtocols.size > 1
                          ? '自动：按模型自带 npm 推导协议；固定后该模型始终使用所选协议。'
                          : providerProtocols.has('chat')
                            ? '当前供应商模型目录仅提供 OpenAI Chat 协议，暂无可切换协议。'
                            : '当前供应商模型目录仅提供一种协议，暂无可切换协议。'}
                      </p>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>客户端标识</span>
                          <Tooltip
                            text="决定该模型请求发往上游时携带的 User-Agent；模型单独配置优先于供应商配置。"
                            label="客户端标识说明"
                          />
                        </div>
                      </div>
                      <Select
                        value={
                          modelSettingsDraft.clientIdentity === ''
                            ? MODEL_IDENTITY_INHERIT
                            : modelSettingsDraft.clientIdentity
                        }
                        onChange={(value) =>
                          setModelSettingsDraft((prev) =>
                            prev
                              ? {
                                  ...prev,
                                  clientIdentity:
                                    value === MODEL_IDENTITY_INHERIT
                                      ? ''
                                      : (value as ClientIdentity),
                                }
                              : prev,
                          )
                        }
                        label="客户端标识"
                        size="md"
                        width="full"
                        options={[
                          {
                            value: MODEL_IDENTITY_INHERIT,
                            label: `跟随供应商（${providerClientIdentityLabel}）`,
                            description: '使用供应商配置',
                          },
                          ...CLIENT_IDENTITY_OPTIONS.map((option) => ({
                            value: option.value,
                            label: option.label,
                            description: option.sample,
                          })),
                        ]}
                      />
                      <p className={providerStyles.msHint}>
                        模型单独配置优先于供应商配置；跟随供应商时使用当前供应商的客户端标识（
                        {providerClientIdentityLabel}）。
                      </p>
                    </section>

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>上下文与输出</span>
                        </div>
                      </div>
                      <div className={providerStyles.msGrid2}>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>上下文窗口</span>
                          <Input
                            mono
                            value={modelSettingsDraft.contextWindow}
                            onChange={(event) =>
                              updateModelSettingNumber('contextWindow', event.target.value)
                            }
                            inputMode="numeric"
                            placeholder={
                              availableModels.find((item) => item.id === modelSettingsId)?.context
                                ? `默认 ${availableModels.find((item) => item.id === modelSettingsId)?.context}`
                                : '如 128000'
                            }
                            autoComplete="off"
                            suffix={<span className={providerStyles.msUnit}>tokens</span>}
                          />
                        </label>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>最大输出</span>
                          <Input
                            mono
                            value={modelSettingsDraft.maxOutput}
                            onChange={(event) =>
                              updateModelSettingNumber('maxOutput', event.target.value)
                            }
                            inputMode="numeric"
                            placeholder="如 8192"
                            autoComplete="off"
                            suffix={<span className={providerStyles.msUnit}>tokens</span>}
                          />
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
                          <Input
                            value={modelSettingsDraft.priceInput}
                            onChange={(event) =>
                              updateModelSettingNumber('priceInput', event.target.value)
                            }
                            inputMode="decimal"
                            placeholder="0.00"
                            autoComplete="off"
                            prefix={<span className={providerStyles.msPrefix}>$</span>}
                            suffix={<span className={providerStyles.msUnit}>/ 1M</span>}
                          />
                        </label>
                        <label className={providerStyles.msField}>
                          <span className={providerStyles.msFieldLabel}>输出价格</span>
                          <Input
                            value={modelSettingsDraft.priceOutput}
                            onChange={(event) =>
                              updateModelSettingNumber('priceOutput', event.target.value)
                            }
                            inputMode="decimal"
                            placeholder="0.00"
                            autoComplete="off"
                            prefix={<span className={providerStyles.msPrefix}>$</span>}
                            suffix={<span className={providerStyles.msUnit}>/ 1M</span>}
                          />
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

                    <section className={providerStyles.msSection}>
                      <div className={providerStyles.msSectionHead}>
                        <div className={providerStyles.msLabelRow}>
                          <span className={providerStyles.msLabel}>模型映射</span>
                          <Tooltip
                            text="将客户端请求的模型别名映射到当前模型"
                            label="模型映射说明"
                          />
                        </div>
                        <Button
                          type="button"
                          variant="link"
                          size="sm"
                          onClick={addModelMapping}
                        >
                          <Plus size={12} aria-hidden="true" />
                          添加映射
                        </Button>
                      </div>
                      <div className={providerStyles.msMapList}>
                        {modelMappingRows.length === 0 ? (
                          <div className={providerStyles.msEmpty}>
                            当前模型暂无映射。添加后，客户端可用别名请求该模型。
                          </div>
                        ) : (
                          modelMappingRows.map((row) => (
                            <div key={row.key} className={providerStyles.msMapRow}>
                              <Input
                                size="sm"
                                mono
                                id={`plugin-mapping-alias-${row.key}`}
                                className={providerStyles.editInput}
                                value={row.alias}
                                onChange={(event) => updateModelMapping(row.key, event.target.value)}
                                placeholder="客户端模型名，如 deepseek-v3"
                                autoComplete="off"
                                spellCheck={false}
                                aria-label="客户端模型名"
                              />
                              <span className={providerStyles.msArrow} aria-hidden="true">
                                →
                              </span>
                              <code
                                className={providerStyles.msMapTarget}
                                title={modelSettingsId}
                              >
                                {modelSettingsId}
                              </code>
                              <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                iconOnly
                                onClick={() => removeModelMapping(row.key)}
                                title="移除映射"
                                aria-label="移除映射"
                              >
                                <X size={14} strokeWidth={1.8} aria-hidden="true" />
                              </Button>
                            </div>
                          ))
                        )}
                      </div>
                    </section>

                    <div className={styles.modelSettingsFooter}>
                      {provider.modelSettings?.[modelSettingsId] ? (
                        <Button
                          type="button"
                           variant="secondary" size="xs"
                          disabled={modelSettingsSaving}
                          onClick={() => void handleResetModelSettings()}
                        >
                          恢复默认
                        </Button>
                      ) : (
                        <span />
                      )}
                      <span className={styles.modelSettingsHint}>留空字段使用插件默认值</span>
                    </div>
                  </DialogBody>
            </Dialog>
          ) : null}
    </Dialog>
  )
}

function ModelChip({
  model,
  settings,
  selected,
  testState,
  onToggle,
  onContextMenu,
}: {
  model: PluginProviderModel
  settings?: PluginProviderModelSettings
  selected: boolean
  testState?: TestState
  onToggle: () => void
  onContextMenu: (event: ReactMouseEvent<HTMLButtonElement>) => void
}) {
  const contextValue =
    settings?.contextWindow ?? (model.context > 0 ? model.context : (lookupModelsDev(model.id)?.context ?? 0))
  const context = formatContext(contextValue)
  const rate = model.rate ?? 0
  const rateWas = model.rateWas ?? 0
  const hasRate = rate > 0 || rateWas > rate
  const rateTitle =
    rate > 0
      ? rateWas > rate
        ? `每次请求消耗 ${formatCreditRate(rate)} 积分，折扣前 ${formatCreditRate(rateWas)}`
        : `每次请求消耗 ${formatCreditRate(rate)} 积分`
      : rateWas > rate
        ? `当前免费，折扣前 ${formatCreditRate(rateWas)}`
        : ''
  const protocolOverride =
    settings?.protocol && settings.protocol !== model.protocol ? settings.protocol : ''
  const titleLines: string[] = []
  if (testState) {
    titleLines.push(
      testState.state === 'fail'
        ? `测试失败：${testState.error ?? '无响应'}`
        : testState.state === 'ok'
          ? `测试通过 · ${testState.latencyMs} ms`
          : '测试中',
    )
  }
  if (model.name && model.name !== model.id) titleLines.push(model.name)
  titleLines.push(model.id)
  if (model.tag) titleLines.push(model.tag)
  if (protocolOverride) titleLines.push(`请求协议：${pluginProtocolLabel(protocolOverride)}`)
  const title = titleLines.join('\n')
  return (
    <button
      type="button"
      className={providerStyles.modelChip}
      data-model-id={model.id}
      data-selected={selected}
      data-test-state={testState?.state ?? 'idle'}
      role="checkbox"
      aria-checked={selected}
      aria-haspopup="menu"
      title={title}
      onClick={onToggle}
      onContextMenu={onContextMenu}
    >
      <span className={providerStyles.chipCheck}>
        {testState?.state === 'testing' ? (
          <LoaderCircle size={10} strokeWidth={2.4} className={styles.spin} aria-hidden="true" />
        ) : testState?.state === 'fail' ? (
          <X size={10} strokeWidth={2.6} aria-hidden="true" />
        ) : (
          <Check size={10} strokeWidth={2.6} aria-hidden="true" />
        )}
      </span>
      <span>{model.name || model.id}</span>
      {model.free ? <span className={styles.badgeFree}>免费</span> : null}
      {hasRate ? (
        <span className={styles.badgeRate} title={rateTitle}>
          {rateWas > rate ? <s>{formatCreditRate(rateWas)}</s> : null}
          {rate > 0 ? <span>{formatCreditRate(rate)}</span> : null}
        </span>
      ) : null}
      {model.tag ? (
        <span className={styles.badgeTag} title={model.tag}>
          {model.tag}
        </span>
      ) : null}
      {protocolOverride ? (
        <span
          className={styles.badgeMuted}
          title={`请求协议固定为 ${pluginProtocolLabel(protocolOverride)}`}
        >
          {pluginProtocolShortLabel(protocolOverride)}
        </span>
      ) : null}
      {context ? (
        <span className={providerStyles.chipMeta} title={`上下文窗口 ${contextValue} tokens`}>
          {context}
        </span>
      ) : null}
    </button>
  )
}
