import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react'
import {
  Activity,
  Check,
  ChevronDown,
  Copy,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  Pencil,
  Plus,
  Radar,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react'
import {
  createProvider,
  deleteProvider,
  detectProvider,
  fetchProviderKey,
  fetchProviderModels,
  testProviderModel,
  updateProvider,
  updateProviderModelSettings,
  type ClientIdentity,
  type CreateProviderInput,
  type ModelSettings,
  type PublicProvider,
  type TestProviderModelResult,
  type UpdateProviderInput,
} from '@/api/client'
import { useProviderFavicon } from '@/utils/providerFavicon'
import {
  MODEL_KIND_LABELS,
  MODEL_KIND_ORDER,
  groupRank,
  modelGroupFor,
  modelKindFor,
  sortModelIds,
  type ModelKind,
} from '@/utils/modelGroups'
import { lookupModelsDev } from '@/utils/modelsDev'
import {
  Button,
  ConfirmDialog,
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
import { ModelContextMenu } from '@/components/ModelContextMenu'
import { ProviderAdvancedFields } from '@/components/ProviderAdvancedFields'
import { copyText } from '@/utils/clipboard'
import { errorText } from '@/utils/errors'
import {
  MODEL_CAPABILITIES,
  MODEL_INPUT_TYPES,
  MODEL_REASONING_EFFORTS,
  buildModelSettings,
  defaultModelSettingsDraft,
  draftFromModelSettings,
  formatContextLabel,
  hasMeaningfulModelSettings,
  type ModelSettingsDraft,
  type ModelSettingsMultiField,
  type ModelSettingsNumberField,
} from '@/utils/modelSettings'
import { deriveProviderId } from '@/utils/providerId'
import { baseUrlForProtocol } from '@/utils/providerUrl'
import {
  collectExtraBody,
  collectHeaders,
  type HeaderRow,
} from '@/utils/providerAdvanced'
import { PROTOCOL_LABELS, PROTOCOL_ORDER } from '@/constants/protocols'
import { CLIENT_IDENTITY_OPTIONS } from '@/constants/clientIdentity'
import type { Protocol } from '@/types'
import styles from './ProviderDialog.module.css'

const DEFAULT_ACCENT = '#6E73F7'
const MODEL_IDENTITY_INHERIT = 'inherit'
const TEST_CONCURRENCY = 3
const TEST_LIMIT = 20
const ID_RE = /^[a-z0-9][a-z0-9._-]*$/
const URL_RE = /^https?:\/\/[^\s]+$/i
const PRICE_RE = /^\d*(\.\d{0,4})?$/

const PROTOCOL_META: Record<Protocol, { placeholder: string; hint: string }> = {
  openai: {
    placeholder: 'https://api.openai.com/v1',
    hint: 'Chat Completions，适用于大多数兼容 OpenAI 的客户端与 SDK。',
  },
  responses: {
    placeholder: 'https://api.openai.com/v1',
    hint: 'OpenAI Responses API，适用于 Codex 等客户端。',
  },
  anthropic: {
    placeholder: 'https://api.anthropic.com',
    hint: 'Anthropic Messages API，适用于 Claude Code 与 Anthropic SDK。',
  },
  gemini: {
    placeholder: 'https://generativelanguage.googleapis.com',
    hint: 'Gemini generateContent API，适用于 Gemini CLI 与 google-genai SDK。',
  },
}

type ProtocolUrls = Record<Protocol, string>
type InvalidField = 'id' | 'name' | 'endpoint' | null
type Result<T> = { ok: true; value: T } | { ok: false; error: string }

interface MappingRow {
  key: number
  alias: string
  target: string
}

interface DraftKey {
  key: number
  value: string
  revealed: boolean
}

type TestState =
  | { state: 'testing' }
  | { state: 'ok'; latencyMs: number }
  | { state: 'fail'; error?: string }

interface ContextMenuState {
  modelId: string
  x: number
  y: number
}

interface ProviderDialogProps {
  open: boolean
  provider: PublicProvider | null
  existingIds: string[]
  onClose: () => void
  onSaved: () => Promise<void> | void
}

function emptyProtocolUrls(): ProtocolUrls {
  return { openai: '', responses: '', anthropic: '', gemini: '' }
}

function emptyTouchedUrls(): Record<Protocol, boolean> {
  return { openai: false, responses: false, anthropic: false, gemini: false }
}

function splitKeyValues(raw: string): string[] {
  return raw
    .split(/[\s,，]+/)
    .map((part) => part.trim())
    .filter(Boolean)
}

function cleanModelIds(list: string[]): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const raw of list) {
    const id = raw.trim()
    if (id && !seen.has(id)) {
      seen.add(id)
      out.push(id)
    }
  }
  return out
}

function modelSettingsSnapshot(
  modelId: string | null,
  draft: ModelSettingsDraft | undefined,
  mappings: MappingRow[],
): string {
  if (!modelId) return ''
  const normalizedDraft = draft
    ? {
        protocol: draft.protocol,
        contextWindow: draft.contextWindow,
        maxOutput: draft.maxOutput,
        priceInput: draft.priceInput,
        priceOutput: draft.priceOutput,
        inputTypes: draft.inputTypes,
        capabilities: draft.capabilities,
        reasoningEfforts: draft.reasoningEfforts,
        clientIdentity: draft.clientIdentity,
      }
    : null
  const mappingPairs = mappings
    .filter((row) => row.target === modelId && row.alias.trim() !== '')
    .map((row) => [row.alias.trim(), row.target] as const)
    .sort((a, b) => a[0].localeCompare(b[0]))
  return JSON.stringify({ draft: normalizedDraft, mappings: mappingPairs })
}

function maskDraftKey(value: string): string {
  const trimmed = value.trim()
  if (trimmed.length <= 6) return '••••••'
  return `${trimmed.slice(0, 3)}••••••••${trimmed.slice(-4)}`
}

function collectModelMap(rows: MappingRow[]): Result<Record<string, string>> {
  const map: Record<string, string> = {}
  for (const row of rows) {
    const alias = row.alias.trim()
    const target = row.target.trim()
    if (!alias && !target) continue
    if (!alias || !target) {
      return { ok: false, error: '模型映射别名与上游模型不能为空' }
    }
    if (alias in map) return { ok: false, error: `模型映射别名「${alias}」重复` }
    map[alias] = target
  }
  return { ok: true, value: map }
}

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

export function ProviderDialog({
  open,
  provider,
  existingIds,
  onClose,
  onSaved,
}: ProviderDialogProps) {
  const { showToast } = useToast()
  const isSubscription = provider?.authMode === 'subscription'
  const faviconSrc = useProviderFavicon(provider)

  const [providerId, setProviderId] = useState('')
  const [idTouched, setIdTouched] = useState(false)
  const [name, setName] = useState('')
  const [protocol, setProtocol] = useState<Protocol>('openai')
  const [baseUrls, setBaseUrls] = useState<ProtocolUrls>(emptyProtocolUrls)
  const [enabled, setEnabled] = useState(true)
  const [selectedModels, setSelectedModels] = useState<string[]>([])
  const [fetchedModels, setFetchedModels] = useState<string[]>([])
  const [extraModels, setExtraModels] = useState<string[]>([])
  const [modelFilter, setModelFilter] = useState('')
  const [manualModel, setManualModel] = useState('')
  const [fetching, setFetching] = useState(false)
  const [detecting, setDetecting] = useState(false)
  const [testStates, setTestStates] = useState<Record<string, TestState>>({})
  const activeTestsRef = useRef<Set<string>>(new Set())
  const testing = useMemo(
    () => Object.values(testStates).some((item) => item.state === 'testing'),
    [testStates],
  )
  const allSelectedTesting =
    selectedModels.length > 0 &&
    selectedModels.every((id) => testStates[id]?.state === 'testing')
  const [newKeys, setNewKeys] = useState<DraftKey[]>([])
  const [removedKeyIndexes, setRemovedKeyIndexes] = useState<number[]>([])
  const [addKeyOpen, setAddKeyOpen] = useState(false)
  const [newKeyValue, setNewKeyValue] = useState('')
  const [newKeyVisible, setNewKeyVisible] = useState(false)
  const [savedKeyPlain, setSavedKeyPlain] = useState<Record<number, string>>({})
  const [revealedSaved, setRevealedSaved] = useState<Record<number, boolean>>({})
  const [editedSavedKeys, setEditedSavedKeys] = useState<Record<number, string>>({})
  const [editingSavedKey, setEditingSavedKey] = useState<{
    index: number
    value: string
    visible: boolean
  } | null>(null)
  const [loadingSavedKey, setLoadingSavedKey] = useState<number | null>(null)
  const [headersRows, setHeadersRows] = useState<HeaderRow[]>([])
  const [extraBodyText, setExtraBodyText] = useState('')
  const [clientIdentity, setClientIdentity] = useState<ClientIdentity>('passthrough')
  const [advancedOpen, setAdvancedOpen] = useState(false)
  const [mappings, setMappings] = useState<MappingRow[]>([])
  const [modelConfigs, setModelConfigs] = useState<Record<string, ModelSettingsDraft>>({})
  const [modelSettingsId, setModelSettingsId] = useState<string | null>(null)
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null)
  const [submitting, setSubmitting] = useState(false)
  const [savingModelSettings, setSavingModelSettings] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteArmed, setDeleteArmed] = useState(false)
  const [invalidField, setInvalidField] = useState<InvalidField>(null)
  const [confirmClose, setConfirmClose] = useState(false)

  const nextRowKey = useRef(0)
  const modelSettingsSnapshotRef = useRef('')
  const nameInputRef = useRef<HTMLInputElement>(null)
  const idInputRef = useRef<HTMLInputElement>(null)
  const initialSnapshotRef = useRef<string | null>(null)
  const urlInputRef = useRef<HTMLInputElement>(null)
  const keyInputRef = useRef<HTMLInputElement>(null)
  const modelSheetRef = useRef<HTMLDivElement>(null)
  const urlTouchedRef = useRef<Record<Protocol, boolean>>(emptyTouchedUrls())
  const protocolLabelId = useId()

  const protocolMeta = PROTOCOL_META[protocol]
  const providerClientIdentityLabel =
    CLIENT_IDENTITY_OPTIONS.find((option) => option.value === clientIdentity)?.label ??
    '透传调用方'
  const activeUrl = baseUrls[protocol] ?? ''
  const trimmedProviderId = providerId.trim()
  const idConflict =
    trimmedProviderId !== '' &&
    existingIds.some((id) => id === trimmedProviderId && id !== provider?.id)

  const dirtySnapshot = JSON.stringify({
    providerId,
    name,
    protocol,
    baseUrls,
    enabled,
    selectedModels,
    fetchedModels,
    extraModels,
    newKeys: newKeys.map((item) => item.value),
    removedKeyIndexes,
    editedSavedKeys: Object.entries(editedSavedKeys).sort(
      ([a], [b]) => Number(a) - Number(b),
    ),
    editingSavedKey: editingSavedKey
      ? [editingSavedKey.index, editingSavedKey.value]
      : null,
    headersRows: headersRows.map((row) => [row.name, row.value]),
    extraBodyText,
    clientIdentity,
    mappings: mappings.map((row) => [row.alias, row.target]),
    modelConfigs,
  })
  const latestSnapshotRef = useRef(dirtySnapshot)
  latestSnapshotRef.current = dirtySnapshot
  const isDirty =
    initialSnapshotRef.current !== null && initialSnapshotRef.current !== latestSnapshotRef.current

  useEffect(() => {
    if (!open) return
    initialSnapshotRef.current = null
    setConfirmClose(false)
    if (provider) {
      setProviderId(provider.id)
      setName(provider.name)
      setProtocol(provider.protocol)
      setEnabled(provider.enabled)
      const urls = emptyProtocolUrls()
      for (const key of PROTOCOL_ORDER) {
        const configured = provider.baseUrls?.[key]
        if (configured) urls[key] = configured
      }
      urls[provider.protocol] = provider.baseUrl || urls[provider.protocol] || ''
      setBaseUrls(urls)
      // 已有供应商各协议地址独立保存，不再自动填充
      urlTouchedRef.current = { openai: true, responses: true, anthropic: true, gemini: true }
      setSelectedModels(cleanModelIds(provider.modelNames ?? []))
      setFetchedModels(cleanModelIds(provider.availableModels ?? []))
      const drafts: Record<string, ModelSettingsDraft> = {}
      for (const [modelId, settings] of Object.entries(provider.modelSettings ?? {})) {
        drafts[modelId] = draftFromModelSettings(settings, modelId)
      }
      setModelConfigs(drafts)
      setMappings(
        Object.entries(provider.modelMap ?? {}).map(([alias, target]) => ({
          key: nextRowKey.current++,
          alias,
          target,
        })),
      )
      setHeadersRows(
        Object.entries(provider.headers ?? {}).map(([headerName, headerValue]) => ({
          key: nextRowKey.current++,
          name: headerName,
          value: headerValue,
        })),
      )
      setExtraBodyText(
        Object.keys(provider.extraBody ?? {}).length > 0
          ? JSON.stringify(provider.extraBody, null, 2)
          : '',
      )
      setClientIdentity(provider.clientIdentity ?? 'passthrough')
    } else {
      setProviderId('')
      setName('')
      setProtocol('openai')
      setEnabled(true)
      setBaseUrls(emptyProtocolUrls())
      urlTouchedRef.current = emptyTouchedUrls()
      setSelectedModels([])
      setFetchedModels([])
      setModelConfigs({})
      setMappings([])
      setHeadersRows([])
      setExtraBodyText('')
      setClientIdentity('passthrough')
    }
    setIdTouched(false)
    setExtraModels([])
    setModelFilter('')
    setManualModel('')
    setFetching(false)
    setDetecting(false)
    activeTestsRef.current.clear()
    setTestStates({})
    setNewKeys([])
    setRemovedKeyIndexes([])
    setAddKeyOpen(false)
    setNewKeyValue('')
    setNewKeyVisible(false)
    setSavedKeyPlain({})
    setRevealedSaved({})
    setEditedSavedKeys({})
    setEditingSavedKey(null)
    setLoadingSavedKey(null)
    setAdvancedOpen(false)
    setModelSettingsId(null)
    setContextMenu(null)
    setSubmitting(false)
    setSavingModelSettings(false)
    setDeleting(false)
    setDeleteArmed(false)
    setInvalidField(null)
    const initialTimer = window.setTimeout(() => {
      initialSnapshotRef.current = latestSnapshotRef.current
    }, 0)
    return () => window.clearTimeout(initialTimer)
  }, [open, provider?.id])

  const savedKeys = useMemo(
    () =>
      (provider?.apiKeyPreviews ?? [])
        .map((preview, index) => ({ preview, index }))
        .filter(({ index }) => !removedKeyIndexes.includes(index)),
    [provider?.apiKeyPreviews, removedKeyIndexes],
  )

  const selectedSet = useMemo(() => new Set(selectedModels), [selectedModels])

  const availableModels = useMemo(() => {
    const seen = new Set<string>()
    const out: string[] = []
    for (const raw of [...fetchedModels, ...extraModels, ...selectedModels]) {
      const id = raw.trim()
      if (id && !seen.has(id)) {
        seen.add(id)
        out.push(id)
      }
    }
    return out
  }, [fetchedModels, extraModels, selectedModels])

  const modelSections = useMemo(() => {
    const keyword = modelFilter.trim().toLowerCase()
    const sections = new Map<ModelKind, Map<string, string[]>>()
    for (const id of availableModels) {
      if (keyword && !id.toLowerCase().includes(keyword)) continue
      const kind = modelKindFor(id)
      const group = modelGroupFor(id)
      let families = sections.get(kind)
      if (!families) {
        families = new Map<string, string[]>()
        sections.set(kind, families)
      }
      const list = families.get(group)
      if (list) list.push(id)
      else families.set(group, [id])
    }
    return MODEL_KIND_ORDER.flatMap((kind) => {
      const families = sections.get(kind)
      if (!families) return []
      const groups = [...families.entries()]
        .sort((a, b) => groupRank(a[0]) - groupRank(b[0]) || a[0].localeCompare(b[0]))
        .map(
          ([group, ids]) =>
            [group, sortModelIds(ids)] as [string, string[]],
        )
      const count = groups.reduce((total, [, ids]) => total + ids.length, 0)
      return [{ kind, label: MODEL_KIND_LABELS[kind], count, groups }]
    })
  }, [availableModels, modelFilter])

  const closeModelSettings = useCallback(() => {
    setMappings((rows) =>
      rows.filter((row) => !(row.target === modelSettingsId && row.alias.trim() === '')),
    )
    setModelSettingsId(null)
  }, [modelSettingsId])

  const closeContextMenu = useCallback(() => setContextMenu(null), [])

  const updateModelConfig = useCallback(
    (modelId: string, updater: (current: ModelSettingsDraft) => ModelSettingsDraft) => {
      setModelConfigs((prev) => {
        const current = prev[modelId] ?? defaultModelSettingsDraft(modelId)
        return { ...prev, [modelId]: updater(current) }
      })
    },
    [],
  )

  const openModelSettings = useCallback(
    (modelId: string) => {
      setContextMenu(null)
      // Do not materialize a default draft here: opening and closing without
      // edits must leave modelConfigs untouched so the dialog stays clean.
      const initialDraft = modelConfigs[modelId] ?? defaultModelSettingsDraft(modelId)
      modelSettingsSnapshotRef.current = modelSettingsSnapshot(modelId, initialDraft, mappings)
      setModelSettingsId(modelId)
    },
    [mappings, modelConfigs],
  )

  const probeExtras = (): Result<{
    apiKey?: string
    headers: Record<string, string>
    extraBody: Record<string, unknown>
    clientIdentity: ClientIdentity
  }> => {
    const headersResult = collectHeaders(headersRows)
    if (!headersResult.ok) return headersResult
    const extraResult = collectExtraBody(extraBodyText)
    if (!extraResult.ok) return extraResult
    const draftKey = newKeys.map((item) => item.value.trim()).find(Boolean)
    return {
      ok: true,
      value: {
        apiKey: draftKey || undefined,
        headers: headersResult.value,
        extraBody: extraResult.value,
        clientIdentity,
      },
    }
  }

  const guardCurrentUrl = (): Result<string> => {
    const url = activeUrl.trim()
    if (!url) {
      setInvalidField('endpoint')
      urlInputRef.current?.focus()
      return { ok: false, error: `请填写 ${PROTOCOL_LABELS[protocol]} 接口地址` }
    }
    if (!URL_RE.test(url)) {
      setInvalidField('endpoint')
      urlInputRef.current?.focus()
      return { ok: false, error: '接口地址需以 http:// 或 https:// 开头' }
    }
    return { ok: true, value: url }
  }

  const handleDetectProtocol = async () => {
    if (detecting || fetching || testing || isSubscription) return
    const urlResult = guardCurrentUrl()
    if (!urlResult.ok) {
      showToast('error', urlResult.error)
      return
    }
    const extrasResult = probeExtras()
    if (!extrasResult.ok) {
      showToast('error', extrasResult.error)
      return
    }
    const extras = extrasResult.value
    const previousProtocol = protocol
    setDetecting(true)
    try {
      const result = await detectProvider({
        id: provider?.id,
        baseUrl: urlResult.value,
        apiKey: extras.apiKey,
        model: selectedModels[0],
        headers: extras.headers,
        extraBody: extras.extraBody,
        clientIdentity: extras.clientIdentity,
      })
      if (result.detected) {
        const detected = result.detected
        if (detected !== previousProtocol && !(baseUrls[detected] ?? '').trim()) {
          setBaseUrls((prev) => ({ ...prev, [detected]: urlResult.value }))
          urlTouchedRef.current = { ...urlTouchedRef.current, [detected]: true }
        }
        setProtocol(detected)
        setInvalidField(null)
        if (result.model && selectedModels.length === 0) {
          setSelectedModels([result.model])
          setExtraModels((prev) => (prev.includes(result.model!) ? prev : [...prev, result.model!]))
        }
        showToast('success', `已识别协议：${PROTOCOL_LABELS[detected]}`)
      } else {
        const reason = result.results.find((attempt) => !attempt.ok && attempt.error)?.error
        showToast(
          'error',
          reason ? `检测协议失败：${reason}` : '检测协议失败：未识别到可用协议',
        )
      }
    } catch (err) {
      showToast('error', `检测协议失败：${errorText(err)}`)
    } finally {
      setDetecting(false)
    }
  }

  const handleFetchModels = async () => {
    if (fetching || detecting || testing || isSubscription) return
    const urlResult = guardCurrentUrl()
    if (!urlResult.ok) {
      showToast('error', urlResult.error)
      return
    }
    const extrasResult = probeExtras()
    if (!extrasResult.ok) {
      showToast('error', extrasResult.error)
      return
    }
    setFetching(true)
    try {
      const result = await fetchProviderModels({
        id: provider?.id,
        protocol,
        baseUrl: urlResult.value,
        ...extrasResult.value,
      })
      setFetchedModels(cleanModelIds(result.models))
      setModelFilter('')
      if (provider) void onSaved()
      showToast(
        result.models.length > 0 ? 'success' : 'info',
        result.models.length > 0
          ? `已获取 ${result.models.length} 个模型`
          : '供应商未返回可用模型',
      )
    } catch (err) {
      showToast('error', `获取模型失败：${errorText(err)}`)
    } finally {
      setFetching(false)
    }
  }

  const runModelTests = async (targets: string[], single: boolean) => {
    if (detecting) return
    const requested = cleanModelIds(targets)
    if (requested.length === 0) {
      showToast('warn', '请先选择至少一个模型')
      return
    }
    const models = requested.filter((id) => !activeTestsRef.current.has(id))
    if (models.length === 0) {
      showToast(
        'info',
        single && requested[0] ? `模型 ${requested[0]} 正在测试中` : '所选模型正在测试中',
      )
      return
    }
    if (models.length > TEST_LIMIT) {
      showToast('error', `单次最多测试 ${TEST_LIMIT} 个模型，当前已选 ${models.length} 个`)
      return
    }
    const urlResult = guardCurrentUrl()
    if (!urlResult.ok) {
      showToast('error', urlResult.error)
      return
    }
    const extrasResult = probeExtras()
    if (!extrasResult.ok) {
      showToast('error', extrasResult.error)
      return
    }
    const extras = extrasResult.value

    for (const id of models) activeTestsRef.current.add(id)
    setTestStates((prev) => {
      const next = { ...prev }
      for (const id of models) next[id] = { state: 'testing' }
      return next
    })

    let okCount = 0
    let singleLatency: number | undefined
    const failures: Array<{ model: string; error: string }> = []
    await runPool(models, TEST_CONCURRENCY, async (id) => {
      try {
        const modelIdentity = modelConfigs[id]?.clientIdentity
        const result: TestProviderModelResult = await testProviderModel({
          id: provider?.id,
          protocol,
          baseUrl: urlResult.value,
          ...extras,
          clientIdentity: modelIdentity ? modelIdentity : extras.clientIdentity,
          model: id,
        })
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
      const model = models[0] ?? ''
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
          ? `测试模型完成：${models.length} 个全部可用`
          : `测试模型完成：${okCount} 个可用，${failed} 个失败`,
      )
    }
  }

  const toggleModel = (id: string) => {
    setSelectedModels((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    )
  }

  const addManualModel = () => {
    const id = manualModel.trim()
    if (!id) {
      showToast('error', '请输入模型 ID')
      return
    }
    if (selectedModels.includes(id)) {
      showToast('info', '模型已在列表中')
      return
    }
    setExtraModels((prev) => (prev.includes(id) ? prev : [...prev, id]))
    setSelectedModels((prev) => [...prev, id])
    setManualModel('')
    showToast('success', `已添加 ${id}`)
  }

  const selectAllModels = () => {
    if (availableModels.length === 0) {
      showToast('warn', '请先获取模型')
      return
    }
    setSelectedModels(availableModels)
    showToast('info', `已选择全部 ${availableModels.length} 个模型`)
  }

  const clearModels = () => {
    setSelectedModels([])
  }

  const addKeysFromInput = () => {
    const values = splitKeyValues(newKeyValue)
    if (values.length === 0) {
      showToast('error', '请输入 API Key')
      keyInputRef.current?.focus()
      return
    }
    const next = [...newKeys]
    let added = 0
    for (const value of values) {
      if (next.some((item) => item.value === value)) continue
      next.push({ key: nextRowKey.current++, value, revealed: false })
      added += 1
    }
    if (added === 0) {
      showToast('info', '密钥已在列表中')
      return
    }
    setNewKeys(next)
    setNewKeyValue('')
    setNewKeyVisible(false)
    showToast('success', `已添加 ${added} 个密钥`)
    window.requestAnimationFrame(() => keyInputRef.current?.focus())
  }

  const openKeyInput = () => {
    setAddKeyOpen(true)
    window.requestAnimationFrame(() => keyInputRef.current?.focus())
  }

  const closeKeyInput = () => {
    setAddKeyOpen(false)
    setNewKeyValue('')
    setNewKeyVisible(false)
  }

  const removeSavedKey = (index: number) => {
    setRemovedKeyIndexes((prev) =>
      prev.includes(index) ? prev : [...prev, index].sort((a, b) => a - b),
    )
    setEditedSavedKeys((prev) => {
      if (!(index in prev)) return prev
      const next = { ...prev }
      delete next[index]
      return next
    })
    setEditingSavedKey((prev) => (prev?.index === index ? null : prev))
  }

  const loadSavedKey = useCallback(
    async (index: number): Promise<string | null> => {
      const providerId = provider?.id
      if (!providerId) return null
      const cached = savedKeyPlain[index]
      if (cached !== undefined) return cached
      setLoadingSavedKey(index)
      try {
        const result = await fetchProviderKey(providerId, index)
        setSavedKeyPlain((prev) => ({ ...prev, [index]: result.key }))
        return result.key
      } catch (err) {
        showToast('error', `读取密钥失败：${errorText(err)}`)
        return null
      } finally {
        setLoadingSavedKey((prev) => (prev === index ? null : prev))
      }
    },
    [provider?.id, savedKeyPlain, showToast],
  )

  const toggleSavedKeyReveal = async (index: number) => {
    if (revealedSaved[index]) {
      setRevealedSaved((prev) => ({ ...prev, [index]: false }))
      return
    }
    if (editedSavedKeys[index] === undefined) {
      const value = await loadSavedKey(index)
      if (value === null) return
    }
    setRevealedSaved((prev) => ({ ...prev, [index]: true }))
  }

  const startEditSavedKey = async (index: number) => {
    if (loadingSavedKey === index) return
    let value = editedSavedKeys[index] ?? savedKeyPlain[index]
    if (value === undefined) {
      const loaded = await loadSavedKey(index)
      if (loaded === null) return
      value = loaded
    }
    setEditingSavedKey({ index, value, visible: false })
  }

  const commitEditSavedKey = () => {
    if (!editingSavedKey) return
    const { index, value } = editingSavedKey
    const nextValue = value.trim()
    if (!nextValue) {
      showToast('error', 'API Key 不能为空')
      return
    }
    const original = savedKeyPlain[index]
    setEditedSavedKeys((prev) => {
      const next = { ...prev }
      if (original === nextValue) delete next[index]
      else next[index] = nextValue
      return next
    })
    setEditingSavedKey(null)
  }

  const removeDraftKey = (key: number) => {
    setNewKeys((prev) => prev.filter((item) => item.key !== key))
  }

  const toggleDraftKey = (key: number) => {
    setNewKeys((prev) =>
      prev.map((item) => (item.key === key ? { ...item, revealed: !item.revealed } : item)),
    )
  }

  const handleCopyDraftKey = async (value: string) => {
    const ok = await copyText(value)
    showToast(ok ? 'success' : 'error', ok ? '已复制密钥' : '复制密钥失败')
  }

  const handleCopyModelId = async (modelId: string) => {
    const ok = await copyText(modelId)
    showToast(ok ? 'success' : 'error', ok ? '已复制模型 ID' : '复制模型 ID 失败')
  }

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

  const updateHeaderRow = (key: number, patch: Partial<Omit<HeaderRow, 'key'>>) => {
    setHeadersRows((rows) => rows.map((row) => (row.key === key ? { ...row, ...patch } : row)))
  }

  const updateMapping = (key: number, alias: string) => {
    setMappings((rows) => rows.map((row) => (row.key === key ? { ...row, alias } : row)))
  }

  const addMapping = () => {
    if (!modelSettingsId) return
    const key = nextRowKey.current++
    setMappings((rows) => [...rows, { key, alias: '', target: modelSettingsId }])
    window.requestAnimationFrame(() =>
      document.getElementById(`mapping-alias-${key}`)?.focus(),
    )
  }

  const removeMapping = (key: number) => {
    setMappings((rows) => rows.filter((row) => row.key !== key))
  }

  const toggleConfigMulti = (modelId: string, field: ModelSettingsMultiField, value: string) => {
    updateModelConfig(modelId, (current) => {
      const list = current[field]
      const next = list.includes(value)
        ? list.filter((item) => item !== value)
        : [...list, value]
      return { ...current, [field]: next }
    })
  }

  const updateConfigNumber = (modelId: string, field: ModelSettingsNumberField, raw: string) => {
    if (field === 'contextWindow' || field === 'maxOutput') {
      const digits = raw.replace(/\D/g, '')
      updateModelConfig(modelId, (current) => ({ ...current, [field]: digits }))
      return
    }
    if (!PRICE_RE.test(raw)) return
    updateModelConfig(modelId, (current) => ({ ...current, [field]: raw }))
  }

  const buildModelFields = (): Result<{
    modelMap: Record<string, string>
    modelSettings: Record<string, ModelSettings>
  }> => {
    // 新增但未填写别名的映射行视为空白草稿，直接忽略
    const activeMappings = mappings.filter((row) => row.alias.trim() !== '')
    const mapResult = collectModelMap(activeMappings)
    if (!mapResult.ok) return mapResult
    const apiModelSettings: Record<string, ModelSettings> = {}
    for (const [modelId, draft] of Object.entries(modelConfigs)) {
      if (!hasMeaningfulModelSettings(draft)) continue
      const built = buildModelSettings(modelId, draft)
      if (!built.ok) {
        setModelSettingsId(modelId)
        return built
      }
      if (built.value.protocol && !(baseUrls[built.value.protocol] ?? '').trim()) {
        setModelSettingsId(modelId)
        return {
          ok: false,
          error: `模型「${modelId}」固定为 ${PROTOCOL_LABELS[built.value.protocol]} 协议，请先填写该协议的 Base URL`,
        }
      }
      apiModelSettings[modelId] = built.value
    }
    return {
      ok: true,
      value: { modelMap: mapResult.value, modelSettings: apiModelSettings },
    }
  }

  const buildPayload = ():
    | { kind: 'create'; input: CreateProviderInput }
    | { kind: 'update'; input: UpdateProviderInput }
    | null => {
    const trimmedName = name.trim()
    if (!trimmedName) {
      setInvalidField('name')
      document.getElementById('nameInput')?.focus()
      showToast('error', '请填写供应商名称')
      return null
    }
    let trimmedId = providerId.trim()
    if (!trimmedId) {
      if (provider) {
        setInvalidField('id')
        idInputRef.current?.focus()
        showToast('error', '请填写供应商标识 ID')
        return null
      }
      trimmedId = deriveProviderId(trimmedName, existingIds)
      setProviderId(trimmedId)
    }
    if (!ID_RE.test(trimmedId)) {
      setInvalidField('id')
      idInputRef.current?.focus()
      showToast('error', 'ID 仅支持小写字母、数字、点、下划线和连字符')
      return null
    }
    if (existingIds.some((id) => id === trimmedId && id !== provider?.id)) {
      setInvalidField('id')
      idInputRef.current?.focus()
      showToast('error', `供应商 ID「${trimmedId}」已存在`)
      return null
    }
    for (const key of PROTOCOL_ORDER) {
      const url = (baseUrls[key] ?? '').trim()
      if (url && !URL_RE.test(url)) {
        setProtocol(key)
        setInvalidField('endpoint')
        urlInputRef.current?.focus()
        showToast('error', `${PROTOCOL_LABELS[key]} 接口地址需以 http:// 或 https:// 开头`)
        return null
      }
    }
    const currentUrl = (baseUrls[protocol] ?? '').trim()
    if (!currentUrl) {
      setInvalidField('endpoint')
      urlInputRef.current?.focus()
      showToast('error', `请填写 ${PROTOCOL_LABELS[protocol]} 接口地址`)
      return null
    }

    const cleanedNewKeys = newKeys.map((item) => item.value.trim()).filter(Boolean)
    if (!isSubscription && savedKeys.length + cleanedNewKeys.length === 0) {
      setAddKeyOpen(true)
      showToast('error', '请至少添加一个 API Key')
      window.requestAnimationFrame(() => keyInputRef.current?.focus())
      return null
    }

    const modelFields = buildModelFields()
    if (!modelFields.ok) {
      showToast('error', modelFields.error)
      return null
    }
    const headersResult = collectHeaders(headersRows)
    if (!headersResult.ok) {
      showToast('error', headersResult.error)
      return null
    }
    const extraResult = collectExtraBody(extraBodyText)
    if (!extraResult.ok) {
      showToast('error', extraResult.error)
      return null
    }

    const payloadUrls: Record<string, string> = {}
    for (const key of PROTOCOL_ORDER) {
      const url = (baseUrls[key] ?? '').trim()
      if (url) payloadUrls[key] = url
    }

    const common = {
      id: trimmedId,
      name: trimmedName,
      protocol,
      baseUrl: currentUrl,
      baseUrls: payloadUrls,
      models: cleanModelIds(selectedModels),
      availableModels: cleanModelIds([...fetchedModels, ...extraModels, ...selectedModels]),
      modelMap: modelFields.value.modelMap,
      modelSettings: modelFields.value.modelSettings,
      accent: provider?.accent ?? DEFAULT_ACCENT,
      enabled,
      headers: headersResult.value,
      extraBody: extraResult.value,
      clientIdentity,
    }

    if (provider) {
      const input: UpdateProviderInput = { ...common }
      if (!isSubscription) {
        input.authMode = 'apiKey'
        input.subscriptionKind = null
        if (cleanedNewKeys.length > 0) input.addApiKeys = cleanedNewKeys
        if (removedKeyIndexes.length > 0) input.removeApiKeys = removedKeyIndexes
        const effectiveEdits: Record<number, string> = { ...editedSavedKeys }
        if (editingSavedKey) {
          const nextValue = editingSavedKey.value.trim()
          if (!nextValue) {
            showToast('error', 'API Key 不能为空')
            return null
          }
          if (savedKeyPlain[editingSavedKey.index] === nextValue) {
            delete effectiveEdits[editingSavedKey.index]
          } else {
            effectiveEdits[editingSavedKey.index] = nextValue
          }
        }
        const keyUpdates = Object.entries(effectiveEdits)
          .map(([rawIndex, value]) => ({ index: Number(rawIndex), key: value.trim() }))
          .filter((item) => !removedKeyIndexes.includes(item.index) && item.key !== '')
          .sort((a, b) => a.index - b.index)
        if (keyUpdates.length > 0) input.updateApiKeys = keyUpdates
      }
      return { kind: 'update', input }
    }

    const input: CreateProviderInput = {
      ...common,
      authMode: 'apiKey',
      subscriptionKind: null,
      apiKeys: cleanedNewKeys,
    }
    return { kind: 'create', input }
  }

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (submitting || deleting) return
    const payload = buildPayload()
    if (!payload) return
    setSubmitting(true)
    try {
      if (payload.kind === 'update' && provider) {
        await updateProvider(provider.id, payload.input)
      } else if (payload.kind === 'create') {
        await createProvider(payload.input)
      }
      await onSaved()
      showToast('success', `供应商 ${name.trim()} 已保存`)
      onClose()
    } catch (err) {
      showToast('error', `保存供应商失败：${errorText(err)}`)
    } finally {
      setSubmitting(false)
    }
  }

  const handleModelSettingsDone = async () => {
    if (savingModelSettings || submitting) return
    if (!provider) {
      closeModelSettings()
      return
    }
    if (
      !modelSettingsId ||
      modelSettingsSnapshotRef.current ===
        modelSettingsSnapshot(
          modelSettingsId,
          modelConfigs[modelSettingsId] ?? defaultModelSettingsDraft(modelSettingsId),
          mappings,
        )
    ) {
      closeModelSettings()
      return
    }
    const modelFields = buildModelFields()
    if (!modelFields.ok) {
      showToast('error', modelFields.error)
      return
    }
    setSavingModelSettings(true)
    try {
      await updateProviderModelSettings(provider.id, modelFields.value)
      await onSaved()
      showToast('success', '模型设置已保存')
      closeModelSettings()
    } catch (err) {
      showToast('error', `模型设置保存失败：${errorText(err)}`)
    } finally {
      setSavingModelSettings(false)
    }
  }

  const handleDelete = async () => {
    if (!provider || deleting || submitting) return
    if (!deleteArmed) {
      setDeleteArmed(true)
      return
    }
    setDeleting(true)
    try {
      await deleteProvider(provider.id)
      await onSaved()
      showToast('success', `供应商 ${name.trim() || provider.name} 已删除`)
      onClose()
    } catch (err) {
      showToast('error', `删除供应商失败：${errorText(err)}`)
      setDeleting(false)
      setDeleteArmed(false)
    }
  }

  const mappingRows = modelSettingsId
    ? mappings.filter((row) => row.target === modelSettingsId)
    : []
  const activeConfig = modelSettingsId
    ? (modelConfigs[modelSettingsId] ?? defaultModelSettingsDraft(modelSettingsId))
    : null

  const renderChoiceGroup = (
    modelId: string,
    field: ModelSettingsMultiField,
    options: Array<[string, string]>,
    selected: string[],
    ariaLabel: string,
  ) => (
    <div className={styles.msChips} role="group" aria-label={ariaLabel}>
      {options.map(([value, label]) => {
        const active = selected.includes(value)
        return (
          <button
            key={value}
            type="button"
            className={styles.msChoice}
            data-selected={active}
            aria-pressed={active}
            onClick={() => toggleConfigMulti(modelId, field, value)}
          >
            <span className={styles.msChoiceCheck}>
              <Check size={10} strokeWidth={2.6} aria-hidden="true" />
            </span>
            <span>{label}</span>
          </button>
        )
      })}
    </div>
  )

  const requestClose = () => {
    if (submitting || deleting) return
    if (isDirty) {
      setConfirmClose(true)
      return
    }
    onClose()
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) requestClose()
      }}
      size="lg"
      onOpenAutoFocus={(event) => {
        event.preventDefault()
        nameInputRef.current?.focus()
      }}
      onEscapeKeyDown={(event) => {
        if (confirmClose) {
          event.preventDefault()
          setConfirmClose(false)
          return
        }
        if (contextMenu) {
          event.preventDefault()
          setContextMenu(null)
          return
        }
        if (modelSettingsId) {
          event.preventDefault()
          void handleModelSettingsDone()
          return
        }
        if (isDirty) {
          event.preventDefault()
          setConfirmClose(true)
        }
      }}
    >
      <DialogHeader
        title={provider ? '编辑供应商' : '添加供应商'}
        subtitle={`${providerId.trim() || '未设置 ID'} / ${name.trim() || '未命名供应商'} · ${PROTOCOL_LABELS[protocol]}`}
        leading={
          <DialogIcon
            style={
              provider
                ? {
                    color: provider.accent,
                    background: `${provider.accent}1a`,
                    borderColor: `${provider.accent}33`,
                  }
                : undefined
            }
          >
            {faviconSrc ? (
              <img src={faviconSrc} alt="" />
            ) : provider ? (
              provider.name.charAt(0).toUpperCase()
            ) : (
              <Sparkles size={19} strokeWidth={1.8} />
            )}
          </DialogIcon>
        }
        extra={
          <div className={styles.headerActions}>
            <div className={styles.enabledToggle}>
              <span className={styles.enabledLabel}>{enabled ? '已启用' : '未启用'}</span>
              <Switch
                checked={enabled}
                onChange={() => setEnabled((value) => !value)}
                label="启用供应商"
              />
            </div>
            <span className={styles.divider} aria-hidden="true" />
          </div>
        }
        closeLabel="关闭弹窗"
      />
      <form onSubmit={handleSubmit} className={styles.form}>
        <DialogBody id="sheetBody">
              <section className={styles.formSection}>
                <div className={styles.sectionHead}>
                  <div className={styles.sectionTitleGroup}>
                    <h3 className={styles.sectionTitle}>连接配置</h3>
                    <Tooltip text="上游服务的基础信息" label="连接配置说明" />
                  </div>
                </div>

                <div className={`${styles.grid2} ${styles.gridIdentity}`}>
                  <div className={styles.field}>
                    <label className={styles.label} htmlFor="nameInput">
                      名称
                    </label>
                    <Input
                      ref={nameInputRef}
                      id="nameInput"
                      size="md"
                      invalid={invalidField === 'name'}
                      value={name}
                      onChange={(event) => {
                        const nextName = event.target.value
                        setName(nextName)
                        setInvalidField(null)
                        if (!provider && !idTouched) {
                          setProviderId(deriveProviderId(nextName, existingIds))
                        }
                      }}
                      placeholder="例如：DeepSeek"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </div>
                  <div className={styles.field}>
                    <div className={styles.labelWithHelp}>
                      <label className={styles.label} htmlFor="providerIdInput">
                        ID
                      </label>
                      <Tooltip
                        text="唯一标识，用于模型引用，如 deepseek/deepseek-chat"
                        label="ID 说明"
                      />
                    </div>
                    <Input
                      ref={idInputRef}
                      id="providerIdInput"
                      size="md"
                      invalid={invalidField === 'id' || idConflict}
                      value={providerId}
                      onChange={(event) => {
                        const nextId = event.target.value
                        setProviderId(nextId)
                        setIdTouched(nextId.trim() !== '')
                        setInvalidField(null)
                      }}
                      placeholder="例如：deepseek"
                      autoComplete="off"
                      spellCheck={false}
                    />
                    {idConflict ? (
                      <p className={`${styles.fieldHint} ${styles.fieldHintError}`}>
                        供应商 ID「{trimmedProviderId}」已存在
                      </p>
                    ) : !provider ? (
                      <p className={styles.fieldHint}>根据名称自动生成（中文转拼音），也可手动修改</p>
                    ) : null}
                  </div>
                </div>

                <div className={styles.field}>
                  <div className={styles.labelWithHelp}>
                    <span id={protocolLabelId} className={styles.label}>
                      Base URL
                    </span>
                    <Tooltip
                      text={`新建供应商时填写任一协议的地址会自动填充其他协议，也可分别修改；已有供应商各协议独立保存。${protocolMeta.hint}`}
                      label="Base URL 说明"
                    />
                  </div>
                  <div
                    id="endpointBox"
                    className={styles.endpointBox}
                    data-invalid={invalidField === 'endpoint'}
                  >
                    <div
                      id="protocolTabs"
                      className={styles.endpointTabs}
                      role="group"
                      aria-labelledby={protocolLabelId}
                    >
                      {PROTOCOL_ORDER.map((value) => {
                        const active = protocol === value
                        return (
                          <button
                            key={value}
                            type="button"
                            className={styles.segBtn}
                            data-protocol={value}
                            data-selected={active}
                            aria-pressed={active}
                            onClick={() => {
                              if (
                                !provider &&
                                protocol !== value &&
                                !urlTouchedRef.current[value] &&
                                activeUrl.trim()
                              ) {
                                const derived = baseUrlForProtocol(activeUrl, value)
                                if (derived) {
                                  setBaseUrls((prev) => ({ ...prev, [value]: derived }))
                                }
                              }
                              setProtocol(value)
                              setInvalidField(null)
                            }}
                          >
                            {PROTOCOL_LABELS[value]}
                          </button>
                        )
                      })}
                    </div>
                    <div className={styles.endpointUrlRow}>
                      <svg className={styles.endpointLinkIcon} viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <path d="M10 13a5 5 0 0 0 7.5.5l2-2a5 5 0 0 0-7-7l-1.2 1.2" />
                        <path d="M14 11a5 5 0 0 0-7.5-.5l-2 2a5 5 0 0 0 7 7l1.2-1.2" />
                      </svg>
                      <Input
                        bare
                        mono
                        ref={urlInputRef}
                        id="baseUrlInput"
                        className={styles.endpointUrlInput}
                        value={activeUrl}
                        onChange={(event) => {
                          const value = event.target.value
                          if (!provider) {
                            urlTouchedRef.current = {
                              ...urlTouchedRef.current,
                              [protocol]: value.trim() !== '',
                            }
                          }
                          setBaseUrls((prev) => {
                            const next = { ...prev, [protocol]: value }
                            if (provider || !value.trim()) return next
                            for (const target of PROTOCOL_ORDER) {
                              if (target === protocol) continue
                              if (!urlTouchedRef.current[target]) {
                                next[target] = baseUrlForProtocol(value, target)
                              }
                            }
                            return next
                          })
                          setInvalidField(null)
                        }}
                        placeholder={protocolMeta.placeholder}
                        autoComplete="off"
                        spellCheck={false}
                        aria-label={`${PROTOCOL_LABELS[protocol]} Base URL`}
                      />
                      {!isSubscription ? (
                        <Button
                          type="button"
                          id="detectBtn"
                           variant="link" size="xs"
                          onClick={() => void handleDetectProtocol()}
                          disabled={detecting || fetching || testing}
                        >
                          {detecting ? (
                            <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                          ) : (
                            <Radar size={12} aria-hidden="true" />
                          )}
                          {detecting ? '检测中…' : '检测协议'}
                        </Button>
                      ) : null}
                    </div>
                  </div>
                </div>
              </section>

              {!isSubscription ? (
                <section className={styles.formSection} id="keysSection">
                  <div className={styles.sectionHead}>
                    <div className={styles.sectionTitleGroup}>
                      <h3 className={styles.sectionTitle}>API 密钥</h3>
                      <span className={styles.countBadge}>{savedKeys.length + newKeys.length}</span>
                      <Tooltip
                        text="多个密钥按请求轮询，失败时自动切换；可点击眼睛查看明文，或编辑后保存生效。"
                        label="API 密钥说明"
                      />
                    </div>
                  </div>
                  <div className={styles.keyList}>
                    {savedKeys.map(({ preview, index }) => {
                      const editing = editingSavedKey?.index === index
                      const edited = editedSavedKeys[index]
                      const revealed = Boolean(revealedSaved[index])
                      const fullValue = edited ?? savedKeyPlain[index]
                      const shownValue =
                        revealed && fullValue !== undefined
                          ? fullValue
                          : edited !== undefined
                            ? maskDraftKey(edited)
                            : preview
                      return (
                        <div
                          key={`saved-${index}`}
                          className={styles.keyRow}
                          data-editing={editing ? 'true' : undefined}
                        >
                          <KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />
                          {editing && editingSavedKey ? (
                            <Input
                              bare
                              mono
                              size="sm"
                              className={styles.keyEditInput}
                              autoFocus
                              type={editingSavedKey.visible ? 'text' : 'password'}
                              value={editingSavedKey.value}
                              aria-label={`编辑第 ${index + 1} 个密钥`}
                              placeholder="输入新的 API Key"
                              autoComplete="off"
                              spellCheck={false}
                              onChange={(event) =>
                                setEditingSavedKey((prev) =>
                                  prev ? { ...prev, value: event.target.value } : prev,
                                )
                              }
                              onKeyDown={(event) => {
                                if (event.key === 'Enter') {
                                  event.preventDefault()
                                  commitEditSavedKey()
                                }
                              }}
                            />
                          ) : (
                            <code
                              className={styles.keyValue}
                              title={revealed && fullValue !== undefined ? fullValue : undefined}
                            >
                              {shownValue}
                            </code>
                          )}
                          {!editing && edited !== undefined ? (
                            <span className={styles.keyBadge}>已修改</span>
                          ) : null}
                          <div className={styles.keyActions}>
                            {editing && editingSavedKey ? (
                              <>
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  iconOnly
                                  onClick={() =>
                                    setEditingSavedKey((prev) =>
                                      prev ? { ...prev, visible: !prev.visible } : prev,
                                    )
                                  }
                                  aria-label={editingSavedKey.visible ? '隐藏密钥' : '显示密钥'}
                                  title={editingSavedKey.visible ? '隐藏密钥' : '显示密钥'}
                                >
                                  {editingSavedKey.visible ? (
                                    <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                                  ) : (
                                    <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                                  )}
                                </Button>
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  iconOnly
                                  onClick={commitEditSavedKey}
                                  aria-label="保存密钥"
                                  title="保存密钥"
                                >
                                  <Check size={14} strokeWidth={1.8} aria-hidden="true" />
                                </Button>
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  iconOnly
                                  onClick={() => setEditingSavedKey(null)}
                                  aria-label="取消编辑"
                                  title="取消编辑"
                                >
                                  <X size={14} strokeWidth={1.8} aria-hidden="true" />
                                </Button>
                              </>
                            ) : (
                              <>
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  iconOnly
                                  disabled={loadingSavedKey === index}
                                  onClick={() => void toggleSavedKeyReveal(index)}
                                  aria-label={revealed ? '隐藏密钥' : '显示密钥'}
                                  title={revealed ? '隐藏密钥' : '显示密钥'}
                                >
                                  {loadingSavedKey === index ? (
                                    <LoaderCircle
                                      size={14}
                                      className={styles.spin}
                                      aria-hidden="true"
                                    />
                                  ) : revealed ? (
                                    <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                                  ) : (
                                    <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                                  )}
                                </Button>
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  iconOnly
                                  disabled={loadingSavedKey === index}
                                  onClick={() => void startEditSavedKey(index)}
                                  aria-label={`编辑已保存密钥 ${index + 1}`}
                                  title="编辑密钥"
                                >
                                  <Pencil size={14} strokeWidth={1.8} aria-hidden="true" />
                                </Button>
                                <Button
                                  type="button"
                                  variant="ghost" size="xs" iconOnly
                                  onClick={() => removeSavedKey(index)}
                                  aria-label={`移除已保存密钥 ${index + 1}`}
                                  title="移除密钥"
                                >
                                  <X size={14} strokeWidth={1.8} aria-hidden="true" />
                                </Button>
                              </>
                            )}
                          </div>
                        </div>
                      )
                    })}
                    {newKeys.map((item) => (
                      <div key={`draft-${item.key}`} className={styles.keyRow}>
                        <KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />
                        <code className={styles.keyValue}>
                          {item.revealed ? item.value : maskDraftKey(item.value)}
                        </code>
                        <span className={styles.keyBadge}>待保存</span>
                        <div className={styles.keyActions}>
                          <Button
                            type="button"
                             variant="ghost" size="xs" iconOnly
                            onClick={() => toggleDraftKey(item.key)}
                            aria-label={item.revealed ? '隐藏密钥' : '显示密钥'}
                            title={item.revealed ? '隐藏密钥' : '显示密钥'}
                          >
                            {item.revealed ? (
                              <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                            ) : (
                              <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                            )}
                          </Button>
                          <Button
                            type="button"
                             variant="ghost" size="xs" iconOnly
                            onClick={() => void handleCopyDraftKey(item.value)}
                            aria-label="复制密钥"
                            title="复制密钥"
                          >
                            <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
                          </Button>
                          <Button
                            type="button"
                             variant="danger-ghost" size="xs" iconOnly
                            onClick={() => removeDraftKey(item.key)}
                            aria-label="移除密钥"
                            title="移除密钥"
                          >
                            <Trash2 size={14} strokeWidth={1.8} aria-hidden="true" />
                          </Button>
                        </div>
                      </div>
                    ))}
                  </div>
                  <Button
                    variant="secondary"
                    size="sm"
                    className={styles.keyAddTrigger}
                    hidden={addKeyOpen}
                    onClick={openKeyInput}
                  >
                    <Plus size={14} strokeWidth={1.9} aria-hidden="true" />
                    添加密钥
                  </Button>
                  <div className={styles.keyAddRow} hidden={!addKeyOpen}>
                    <Input
                      mono
                      size="sm"
                      ref={keyInputRef}
                      wrapperClassName={styles.keyAddInput}
                      prefix={<KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />}
                      suffix={
                        <Button
                          variant="ghost"
                          size="xs"
                          iconOnly
                          onClick={() => setNewKeyVisible((value) => !value)}
                          aria-label={newKeyVisible ? '隐藏密钥' : '显示密钥'}
                          title={newKeyVisible ? '隐藏密钥' : '显示密钥'}
                        >
                          {newKeyVisible ? (
                            <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                          ) : (
                            <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                          )}
                        </Button>
                      }
                      type={newKeyVisible ? 'text' : 'password'}
                      value={newKeyValue}
                      onChange={(event) => setNewKeyValue(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') {
                          event.preventDefault()
                          addKeysFromInput()
                        }
                      }}
                      placeholder="输入新的 API Key"
                      autoComplete="off"
                      spellCheck={false}
                    />
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={addKeysFromInput}
                    >
                      添加
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      iconOnly
                      onClick={closeKeyInput}
                      aria-label="收起输入框"
                      title="收起"
                    >
                      <X size={14} strokeWidth={1.8} aria-hidden="true" />
                    </Button>
                  </div>
                </section>
              ) : null}

              <section className={styles.formSection} id="modelsSection">
                <div className={styles.sectionHead}>
                  <div className={styles.sectionTitleGroup}>
                    <h3 className={styles.sectionTitle}>模型</h3>
                    <span className={styles.countBadge}>{selectedModels.length}</span>
                    <Tooltip
                      text="已选模型会暴露给客户端；也可手动添加模型 ID。右键模型可测试、复制 ID 或打开高级设置。"
                      label="模型说明"
                    />
                  </div>
                  {!isSubscription ? (
                    <div className={styles.sectionActions}>
                      <Button
                        type="button"
                         variant="secondary" size="sm"
                        onClick={() => void handleFetchModels()}
                        disabled={fetching || testing || detecting}
                      >
                        {fetching ? (
                          <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                        ) : (
                          <RefreshCw size={13} aria-hidden="true" />
                        )}
                        {fetching ? '获取中…' : '获取模型'}
                      </Button>
                      <Button
                        type="button"
                         variant="secondary" size="sm"
                        onClick={() => void runModelTests(selectedModels, false)}
                        disabled={fetching || detecting || allSelectedTesting}
                      >
                        {allSelectedTesting ? (
                          <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                        ) : (
                          <Activity size={13} aria-hidden="true" />
                        )}
                        {allSelectedTesting ? '测试中…' : '测试模型'}
                      </Button>
                    </div>
                  ) : null}
                </div>

                <div className={styles.modelPanel}>
                  <div className={styles.modelToolbar}>
                    <div className={styles.modelToolbarTitle}>
                      模型列表
                      <span>已选 {selectedModels.length} 个</span>
                    </div>
                    <div className={styles.modelTools}>
                      <Input
                        size="sm"
                        mono
                        wrapperClassName={styles.miniSearch}
                        prefix={<Search size={12} aria-hidden="true" />}
                        value={modelFilter}
                        onChange={(event) => setModelFilter(event.target.value)}
                        placeholder="筛选模型"
                        aria-label="筛选模型"
                        spellCheck={false}
                      />
                      <Button
                        type="button"
                         variant="link" size="sm"
                        onClick={selectAllModels}
                      >
                        全选
                      </Button>
                      <Button type="button"  variant="link" size="sm" onClick={clearModels}>
                        清空
                      </Button>
                    </div>
                  </div>

                  {availableModels.length === 0 ? (
                    <div className={styles.modelEmpty}>
                      <Sparkles size={13} aria-hidden="true" />
                      尚未获取模型，点击「获取模型」或手动添加模型 ID
                    </div>
                  ) : modelSections.length === 0 ? (
                    <div className={styles.modelEmpty}>
                      <Search size={13} aria-hidden="true" />
                      没有匹配的模型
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
                            {section.groups.map(([group, ids]) => (
                              <div key={group} className={styles.modelGroup}>
                                <span className={styles.modelGroupLabel}>{group}</span>
                                <div className={styles.modelChipRow}>
                                  {ids.map((id) => {
                                    const isSelected = selectedSet.has(id)
                                    const testState = testStates[id]
                                    const stateTitle =
                                      testState?.state === 'fail'
                                        ? `测试失败：${testState.error ?? '无响应'}`
                                        : testState?.state === 'ok'
                                          ? `测试通过 · ${testState.latencyMs} ms`
                                          : testState?.state === 'testing'
                                            ? '测试中'
                                            : id
                                    return (
                                      <button
                                        key={id}
                                        type="button"
                                        className={styles.modelChip}
                                        data-model-id={id}
                                        data-selected={isSelected}
                                        data-test-state={testState?.state ?? 'idle'}
                                        role="checkbox"
                                        aria-checked={isSelected}
                                        aria-haspopup="menu"
                                        title={stateTitle}
                                        onClick={() => toggleModel(id)}
                                        onContextMenu={(event) => openModelMenu(event, id)}
                                      >
                                        <span className={styles.chipCheck}>
                                          {testState?.state === 'testing' ? (
                                            <LoaderCircle
                                              size={10}
                                              strokeWidth={2.4}
                                              className={styles.spin}
                                              aria-hidden="true"
                                            />
                                          ) : testState?.state === 'fail' ? (
                                            <X size={10} strokeWidth={2.6} aria-hidden="true" />
                                          ) : (
                                            <Check size={10} strokeWidth={2.6} aria-hidden="true" />
                                          )}
                                        </span>
                                        <span>{id}</span>
                                        {(() => {
                                          const draftContext = modelConfigs[id]?.contextWindow?.trim()
                                          const contextLabel = formatContextLabel(
                                            draftContext ||
                                              (lookupModelsDev(id)?.context != null
                                                ? String(lookupModelsDev(id)?.context)
                                                : ''),
                                          )
                                          if (!contextLabel) return null
                                          const titleValue =
                                            draftContext || lookupModelsDev(id)?.context || ''
                                          return (
                                            <span
                                              className={styles.chipMeta}
                                              title={`上下文窗口 ${titleValue} tokens`}
                                            >
                                              {contextLabel}
                                            </span>
                                          )
                                        })()}
                                      </button>
                                    )
                                  })}
                                </div>
                              </div>
                            ))}
                          </div>
                        </section>
                      ))}
                    </div>
                  )}

                  <div className={styles.modelAddRow}>
                    <Input
                      mono
                      size="sm"
                      wrapperClassName={styles.modelAddInput}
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

              <section className={`${styles.formSection} ${styles.advancedSection}`}>
                <div
                  id="advancedToggle"
                  className={styles.advancedToggle}
                  role="button"
                  tabIndex={0}
                  aria-expanded={advancedOpen}
                  aria-controls="advancedBody"
                  onClick={() => setAdvancedOpen((value) => !value)}
                  onKeyDown={(event) => {
                    if (event.target !== event.currentTarget) return
                    if (event.key === 'Enter' || event.key === ' ') {
                      event.preventDefault()
                      setAdvancedOpen((value) => !value)
                    }
                  }}
                >
                  <span className={styles.sectionTitleGroup}>
                    <span className={styles.sectionTitle}>高级设置</span>
                    <Tooltip
                      text="客户端标识、自定义请求头、额外请求体；模型映射与客户端标识覆盖在模型的右键「模型高级设置」中配置。"
                      label="高级设置说明"
                    />
                  </span>
                  <ChevronDown
                    size={16}
                    className={styles.advancedChevron}
                    data-open={advancedOpen}
                    aria-hidden="true"
                  />
                </div>
                {advancedOpen ? (
                  <div id="advancedBody">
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
                      onUpdateHeader={updateHeaderRow}
                      onRemoveHeader={(key) =>
                        setHeadersRows((rows) => rows.filter((item) => item.key !== key))
                      }
                      extraBodyText={extraBodyText}
                      onExtraBodyTextChange={setExtraBodyText}
                    />
                  </div>
                ) : null}
              </section>
            </DialogBody>

            <DialogFooter>
              <div className={styles.footLeft}>
                {provider ? (
                  <Button
                    type="button"
                     variant="danger-soft" size="sm"
                    data-armed={deleteArmed}
                    onClick={() => void handleDelete()}
                    disabled={submitting || deleting}
                  >
                    <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                    {deleting ? '删除中…' : deleteArmed ? '确认删除？' : '删除供应商'}
                  </Button>
                ) : null}
              </div>
              <div className={styles.footRight}>
                <Button variant="secondary" onClick={requestClose}>
                  取消
                </Button>
                <Button
                  type="submit"
                  variant="primary"
                  disabled={submitting || deleting || fetching || testing || detecting}
                >
                  {submitting ? '保存中…' : provider ? '保存修改' : '添加供应商'}
                </Button>
              </div>
            </DialogFooter>
          </form>

          {contextMenu ? (
            <ModelContextMenu
              x={contextMenu.x}
              y={contextMenu.y}
              modelId={contextMenu.modelId}
              testing={testStates[contextMenu.modelId]?.state === 'testing'}
              canTest={!isSubscription}
              onClose={closeContextMenu}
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
                setContextMenu(null)
                openModelSettings(id)
              }}
            />
          ) : null}

          <Dialog
            open={modelSettingsId !== null}
            onOpenChange={(nextOpen) => {
              if (nextOpen) return
              if (provider && modelSettingsId) {
                void handleModelSettingsDone()
              } else {
                closeModelSettings()
              }
            }}
            size="md"
            contentRef={modelSheetRef}
            tabIndex={-1}
            onOpenAutoFocus={(event) => {
              event.preventDefault()
              modelSheetRef.current?.focus()
            }}
          >
            {modelSettingsId && activeConfig ? (
              <>
                <DialogHeader
                  title="模型高级设置"
                  subtitle={`${modelSettingsId} · ${modelGroupFor(modelSettingsId)}`}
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
                      id="modelSettingsDone"
                      disabled={savingModelSettings}
                      onClick={() => void handleModelSettingsDone()}
                    >
                      {savingModelSettings ? '保存中…' : '完成'}
                    </Button>
                  }
                />

                <DialogBody id="modelSettingsBody">
                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>请求协议</span>
                          <Tooltip
                            text="自动：Claude 模型优先走 Anthropic，OpenAI 官方/PipeLLM/Azure 地址上的 GPT 模型优先 Responses，其余跟随供应商当前协议；固定后该模型始终使用所选协议。"
                            label="请求协议说明"
                          />
                        </div>
                      </div>
                      <div className={styles.msChips} role="group" aria-label="请求协议">
                        {(
                          [
                            { value: '' as Protocol | '', label: '自动' },
                            ...PROTOCOL_ORDER.map((value) => ({
                              value: value as Protocol | '',
                              label: PROTOCOL_LABELS[value],
                            })),
                          ]
                        ).map((option) => {
                          const active = activeConfig.protocol === option.value
                          const protocolKey = option.value as Protocol | ''
                          const missingUrl =
                            protocolKey !== '' && !(baseUrls[protocolKey] ?? '').trim()
                          return (
                            <button
                              key={option.value || 'auto'}
                              type="button"
                              className={styles.msChoice}
                              data-selected={active}
                              aria-pressed={active}
                              disabled={missingUrl}
                              title={
                                missingUrl ? '请先在 Base URL 中填写该协议地址' : undefined
                              }
                              onClick={() =>
                                updateModelConfig(modelSettingsId, (current) => ({
                                  ...current,
                                  protocol: protocolKey,
                                }))
                              }
                            >
                              {option.label}
                            </button>
                          )
                        })}
                      </div>
                      <p className={styles.msHint}>
                        自动时按模型与可用 Base URL 选择；固定后该模型始终使用所选协议。
                      </p>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>客户端标识</span>
                          <Tooltip
                            text="决定该模型请求发往上游时携带的 User-Agent；模型单独配置优先于供应商配置。"
                            label="客户端标识说明"
                          />
                        </div>
                      </div>
                      <Select
                        value={
                          activeConfig.clientIdentity === ''
                            ? MODEL_IDENTITY_INHERIT
                            : activeConfig.clientIdentity
                        }
                        onChange={(value) =>
                          updateModelConfig(modelSettingsId, (current) => ({
                            ...current,
                            clientIdentity:
                              value === MODEL_IDENTITY_INHERIT
                                ? ''
                                : (value as ClientIdentity),
                          }))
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
                      <p className={styles.msHint}>
                        模型单独配置优先于供应商配置；跟随供应商时使用当前供应商的客户端标识（
                        {providerClientIdentityLabel}）。
                      </p>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>上下文与输出</span>
                          <Tooltip text="留空时使用默认配置" label="上下文与输出说明" />
                        </div>
                      </div>
                      <div className={styles.msGrid2}>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>上下文窗口</span>
                          <Input
                            mono
                            id="msContextInput"
                            value={activeConfig.contextWindow}
                            onChange={(event) =>
                              updateConfigNumber(
                                modelSettingsId,
                                'contextWindow',
                                event.target.value,
                              )
                            }
                            inputMode="numeric"
                            placeholder="如 128000"
                            autoComplete="off"
                            suffix={<span className={styles.msUnit}>tokens</span>}
                          />
                        </label>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>最大输出</span>
                          <Input
                            mono
                            id="msMaxOutputInput"
                            value={activeConfig.maxOutput}
                            onChange={(event) =>
                              updateConfigNumber(modelSettingsId, 'maxOutput', event.target.value)
                            }
                            inputMode="numeric"
                            placeholder="如 8192"
                            autoComplete="off"
                            suffix={<span className={styles.msUnit}>tokens</span>}
                          />
                        </label>
                      </div>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>价格</span>
                          <Tooltip text="每百万 tokens 单价（USD）" label="价格说明" />
                        </div>
                      </div>
                      <div className={styles.msGrid2}>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>输入价格</span>
                          <Input
                            id="msPriceInput"
                            value={activeConfig.priceInput}
                            onChange={(event) =>
                              updateConfigNumber(modelSettingsId, 'priceInput', event.target.value)
                            }
                            inputMode="decimal"
                            placeholder="0.00"
                            autoComplete="off"
                            prefix={<span className={styles.msPrefix}>$</span>}
                            suffix={<span className={styles.msUnit}>/ 1M</span>}
                          />
                        </label>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>输出价格</span>
                          <Input
                            id="msPriceOutputInput"
                            value={activeConfig.priceOutput}
                            onChange={(event) =>
                              updateConfigNumber(
                                modelSettingsId,
                                'priceOutput',
                                event.target.value,
                              )
                            }
                            inputMode="decimal"
                            placeholder="0.00"
                            autoComplete="off"
                            prefix={<span className={styles.msPrefix}>$</span>}
                            suffix={<span className={styles.msUnit}>/ 1M</span>}
                          />
                        </label>
                      </div>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>输入类型</span>
                          <Tooltip text="模型可接收的内容类型" label="输入类型说明" />
                        </div>
                      </div>
                      {renderChoiceGroup(
                        modelSettingsId,
                        'inputTypes',
                        MODEL_INPUT_TYPES,
                        activeConfig.inputTypes,
                        '输入类型',
                      )}
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>模型能力</span>
                          <Tooltip
                            text="用于客户端识别模型支持的能力"
                            label="模型能力说明"
                          />
                        </div>
                      </div>
                      {renderChoiceGroup(
                        modelSettingsId,
                        'capabilities',
                        MODEL_CAPABILITIES,
                        activeConfig.capabilities,
                        '模型能力',
                      )}
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>推理强度</span>
                          <Tooltip
                            text="支持的推理档位；全不选表示不支持调节"
                            label="推理强度说明"
                          />
                        </div>
                      </div>
                      {renderChoiceGroup(
                        modelSettingsId,
                        'reasoningEfforts',
                        MODEL_REASONING_EFFORTS,
                        activeConfig.reasoningEfforts,
                        '推理强度',
                      )}
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>模型映射</span>
                          <Tooltip
                            text="将客户端请求的模型别名映射到当前模型"
                            label="模型映射说明"
                          />
                        </div>
                        <Button
                          type="button"
                          id="msAddMappingBtn"
                           variant="link" size="sm"
                          onClick={addMapping}
                        >
                          <Plus size={12} aria-hidden="true" />
                          添加映射
                        </Button>
                      </div>
                      <div className={styles.msMapList} id="msMappingList">
                        {mappingRows.length === 0 ? (
                          <div className={styles.msEmpty}>
                            当前模型暂无映射。添加后，客户端可用别名请求该模型。
                          </div>
                        ) : (
                          mappingRows.map((row) => (
                            <div key={row.key} className={styles.msMapRow}>
                              <Input
                                size="sm"
                                mono
                                id={`mapping-alias-${row.key}`}
                                className={styles.editInput}
                                value={row.alias}
                                onChange={(event) => updateMapping(row.key, event.target.value)}
                                placeholder="客户端模型名，如 deepseek-v3"
                                autoComplete="off"
                                spellCheck={false}
                                aria-label="客户端模型名"
                              />
                              <span className={styles.msArrow} aria-hidden="true">
                                →
                              </span>
                              <code className={styles.msMapTarget} title={row.target}>
                                {row.target}
                              </code>
                              <Button
                                type="button"
                                 variant="ghost" size="sm" iconOnly
                                onClick={() => removeMapping(row.key)}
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
                  </DialogBody>
              </>
            ) : null}
          </Dialog>
          <ConfirmDialog
            open={confirmClose}
            onOpenChange={(nextOpen) => {
              if (!nextOpen) setConfirmClose(false)
            }}
            title="放弃未保存的修改？"
            description="关闭后，本次修改不会被保存。"
            confirmLabel="放弃修改"
            cancelLabel="继续编辑"
            tone="danger"
            onConfirm={onClose}
          />
    </Dialog>
  )
}
