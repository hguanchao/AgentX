import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type FormEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react'
import { createPortal } from 'react-dom'
import * as Dialog from '@radix-ui/react-dialog'
import {
  Activity,
  Check,
  ChevronDown,
  CircleHelp,
  Copy,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  Play,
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
  fetchProviderModels,
  testProviderModel,
  updateProvider,
  type ClientIdentity,
  type CreateProviderInput,
  type ModelSettings as ApiModelSettings,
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
  type ModelKind,
} from '@/utils/modelGroups'
import { lookupModelsDev } from '@/utils/modelsDev'
import { Toggle } from '@/components/Toggle'
import { useToast } from '@/components/Toast'
import { CLIENT_IDENTITY_OPTIONS } from '@/constants/clientIdentity'
import { PROTOCOL_LABELS, PROTOCOL_ORDER } from '@/constants/protocols'
import type { Protocol } from '@/types'
import styles from './ProviderDialog.module.css'

const DEFAULT_ACCENT = '#6E73F7'
const TEST_CONCURRENCY = 3
const TEST_LIMIT = 20
const ID_RE = /^[a-z0-9][a-z0-9._-]*$/
const URL_RE = /^https?:\/\/[^\s]+$/i
const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/
const HEADER_VALUE_RE = /^[\t\x20-\x7E]*$/
const PRICE_RE = /^\d*(\.\d{0,4})?$/
const RESERVED_EXTRA_KEYS = new Set([
  'model',
  'messages',
  'input',
  'contents',
  'system',
  'systeminstruction',
  'system_instruction',
  'instructions',
  'tools',
  'stream',
  'stream_options',
])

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

type ProtocolUrls = Record<Protocol, string>
type InvalidField = 'id' | 'name' | 'endpoint' | null
type Result<T> = { ok: true; value: T } | { ok: false; error: string }

interface MappingRow {
  key: number
  alias: string
  target: string
}

interface HeaderRow {
  key: number
  name: string
  value: string
}

interface DraftKey {
  key: number
  value: string
  revealed: boolean
}

interface ModelConfigDraft {
  contextWindow: string
  maxOutput: string
  priceInput: string
  priceOutput: string
  inputTypes: string[]
  capabilities: string[]
  reasoningEfforts: string[]
}

type ModelConfigMultiField = 'inputTypes' | 'capabilities' | 'reasoningEfforts'
type ModelConfigNumberField = 'contextWindow' | 'maxOutput' | 'priceInput' | 'priceOutput'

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
  onClose: () => void
  onSaved: () => Promise<void> | void
}

function emptyProtocolUrls(): ProtocolUrls {
  return { openai: '', responses: '', anthropic: '', gemini: '' }
}

function emptyModelConfig(): ModelConfigDraft {
  return {
    contextWindow: '',
    maxOutput: '',
    priceInput: '',
    priceOutput: '',
    inputTypes: ['text'],
    capabilities: [],
    reasoningEfforts: [],
  }
}

function inferredModelDefaults(modelId: string): Pick<ModelConfigDraft, 'inputTypes' | 'capabilities' | 'reasoningEfforts'> {
  const catalog = lookupModelsDev(modelId)
  if (
    catalog?.inputTypes?.length ||
    catalog?.capabilities?.length ||
    catalog?.reasoningEfforts?.length
  ) {
    return {
      inputTypes: catalog?.inputTypes?.length ? [...catalog.inputTypes] : ['text'],
      capabilities: catalog?.capabilities?.length ? [...catalog.capabilities] : [],
      reasoningEfforts: catalog?.reasoningEfforts?.length ? [...catalog.reasoningEfforts] : [],
    }
  }
  const id = modelId.toLowerCase()
  const reasoning =
    /(deepseek-v4|deepseek-r|gpt-5|gpt-6|(^|[^a-z0-9])o[134]([^0-9]|$)|claude-(3[.-]?7|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|kimi-k[23]|glm-5|grok-4|qwen3|qwq|minimax-m|step-[3-5])/.test(
      id,
    )
  const vision =
    /(deepseek-v4|gpt-4o|gpt-4\.1|gpt-5|gpt-6|claude-(3|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|glm-4\.?6v|glm-5|qwen[34].*vl|qwen[34]|kimi.*vl|kimi-k3|grok.*vision)/.test(
      id,
    )
  return {
    inputTypes: vision ? ['text', 'image'] : ['text'],
    capabilities: reasoning ? ['tools', 'reasoning'] : ['tools'],
    reasoningEfforts: reasoning ? ['low', 'medium', 'high'] : [],
  }
}

function defaultModelConfig(modelId: string): ModelConfigDraft {
  const catalog = lookupModelsDev(modelId)
  return {
    ...emptyModelConfig(),
    ...inferredModelDefaults(modelId),
    contextWindow: catalog?.context ? String(catalog.context) : '',
    maxOutput: catalog?.maxOutput ? String(catalog.maxOutput) : '',
    priceInput: catalog?.priceInput != null ? String(catalog.priceInput) : '',
    priceOutput: catalog?.priceOutput != null ? String(catalog.priceOutput) : '',
  }
}

function draftFromApi(settings: ApiModelSettings | undefined, modelId: string): ModelConfigDraft {
  const defaults = defaultModelConfig(modelId)
  if (!settings) return defaults
  return {
    contextWindow: settings.contextWindow != null ? String(settings.contextWindow) : '',
    maxOutput: settings.maxOutput != null ? String(settings.maxOutput) : '',
    priceInput: settings.priceInput != null ? String(settings.priceInput) : '',
    priceOutput: settings.priceOutput != null ? String(settings.priceOutput) : '',
    inputTypes: settings.inputTypes?.length ? [...settings.inputTypes] : defaults.inputTypes,
    capabilities: settings.capabilities?.length ? [...settings.capabilities] : defaults.capabilities,
    reasoningEfforts: settings.reasoningEfforts?.length
      ? [...settings.reasoningEfforts]
      : defaults.reasoningEfforts,
  }
}

function formatContextLabel(raw: string | undefined): string {
  const value = Number(raw)
  if (!raw || !Number.isFinite(value) || value <= 0) return ''
  if (value >= 1_000_000) return `${Number((value / 1_000_000).toFixed(1))}M`
  if (value >= 1_000) return `${Math.round(value / 1_000)}K`
  return String(Math.round(value))
}


function hasMeaningfulConfig(draft: ModelConfigDraft): boolean {
  const hasNumbers = [
    draft.contextWindow,
    draft.maxOutput,
    draft.priceInput,
    draft.priceOutput,
  ].some((value) => value.trim() !== '')
  const defaultInputs = draft.inputTypes.length === 1 && draft.inputTypes[0] === 'text'
  return (
    hasNumbers ||
    draft.capabilities.length > 0 ||
    draft.reasoningEfforts.length > 0 ||
    !defaultInputs
  )
}

function parseOptionalNumber(raw: string): number | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  const value = Number(trimmed)
  return Number.isFinite(value) ? value : null
}

function toApiModelSettings(draft: ModelConfigDraft): ApiModelSettings {
  const contextWindow = parseOptionalNumber(draft.contextWindow)
  const maxOutput = parseOptionalNumber(draft.maxOutput)
  return {
    contextWindow: contextWindow === null ? null : Math.trunc(contextWindow),
    maxOutput: maxOutput === null ? null : Math.trunc(maxOutput),
    priceInput: parseOptionalNumber(draft.priceInput),
    priceOutput: parseOptionalNumber(draft.priceOutput),
    inputTypes: [...draft.inputTypes],
    capabilities: [...draft.capabilities],
    reasoningEfforts: [...draft.reasoningEfforts],
  }
}

function validateModelConfigDraft(
  modelId: string,
  draft: ModelConfigDraft,
): string | null {
  for (const [label, raw] of [
    ['上下文窗口', draft.contextWindow],
    ['最大输出', draft.maxOutput],
  ] as const) {
    if (raw.trim() && (!/^[1-9]\d*$/.test(raw.trim()) || !Number.isFinite(Number(raw)))) {
      return `模型「${modelId}」${label}需为正整数`
    }
  }
  for (const [label, raw] of [
    ['输入价格', draft.priceInput],
    ['输出价格', draft.priceOutput],
  ] as const) {
    const trimmed = raw.trim()
    if (!trimmed) continue
    if (!/^\d+(\.\d+)?$/.test(trimmed) || !Number.isFinite(Number(trimmed))) {
      return `模型「${modelId}」${label}格式无效`
    }
  }
  return null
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

function maskDraftKey(value: string): string {
  const trimmed = value.trim()
  if (trimmed.length <= 6) return '••••••'
  return `${trimmed.slice(0, 3)}••••••••${trimmed.slice(-4)}`
}

async function copyText(text: string): Promise<boolean> {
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

function collectHeaders(rows: HeaderRow[]): Result<Record<string, string>> {
  const headers: Record<string, string> = {}
  const seen = new Set<string>()
  for (const row of rows) {
    const name = row.name.trim()
    const value = row.value.trim()
    if (!name && !value) continue
    if (!name) return { ok: false, error: '请求头名称不能为空' }
    if (!HEADER_NAME_RE.test(name)) return { ok: false, error: `请求头名称「${name}」格式无效` }
    if (!HEADER_VALUE_RE.test(value)) {
      return { ok: false, error: `请求头「${name}」的值包含不支持的字符` }
    }
    const lower = name.toLowerCase()
    if (seen.has(lower)) return { ok: false, error: `请求头「${name}」重复` }
    seen.add(lower)
    headers[name] = value
  }
  return { ok: true, value: headers }
}

function collectExtraBody(text: string): Result<Record<string, unknown>> {
  const trimmed = text.trim()
  if (!trimmed) return { ok: true, value: {} }
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    return { ok: false, error: '额外请求体 JSON 格式无效' }
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return { ok: false, error: '额外请求体必须是 JSON 对象' }
  }
  const out: Record<string, unknown> = {}
  for (const [rawKey, value] of Object.entries(parsed as Record<string, unknown>)) {
    const forced = rawKey.startsWith('!')
    const key = (forced ? rawKey.slice(1) : rawKey).trim()
    if (!key) return { ok: false, error: '额外请求体字段名不能为空' }
    if (RESERVED_EXTRA_KEYS.has(key.toLowerCase())) {
      return { ok: false, error: `额外请求体不能包含受控字段「${key}」` }
    }
    out[forced ? `!${key}` : key] = value
  }
  return { ok: true, value: out }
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

function HelpTip({ text, label }: { text: string; label: string }) {
  const [open, setOpen] = useState(false)
  const [pinned, setPinned] = useState(false)
  const [pos, setPos] = useState<{
    left: number
    top: number
    placement: 'top' | 'bottom'
    arrowX: number
  } | null>(null)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const tipRef = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    if (!open) {
      setPos(null)
      return
    }
    const trigger = buttonRef.current
    const tip = tipRef.current
    if (!trigger || !tip) return
    const triggerRect = trigger.getBoundingClientRect()
    const tipRect = tip.getBoundingClientRect()
    const pad = 8
    const gap = 7
    let placement: 'top' | 'bottom' = 'top'
    let top = triggerRect.top - tipRect.height - gap
    if (top < pad) {
      placement = 'bottom'
      top = triggerRect.bottom + gap
    }
    if (top + tipRect.height > window.innerHeight - pad) {
      top = Math.max(pad, window.innerHeight - pad - tipRect.height)
    }
    let left = triggerRect.left + triggerRect.width / 2 - tipRect.width / 2
    left = Math.min(Math.max(pad, left), window.innerWidth - tipRect.width - pad)
    const arrowX = Math.min(
      Math.max(12, triggerRect.left + triggerRect.width / 2 - left),
      tipRect.width - 12,
    )
    setPos({
      left: Math.round(left),
      top: Math.round(top),
      placement,
      arrowX: Math.round(arrowX),
    })
  }, [open, text])

  useEffect(() => {
    if (!open) return
    const close = () => {
      setPinned(false)
      setOpen(false)
    }
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null
      if (buttonRef.current?.contains(target) || tipRef.current?.contains(target)) return
      close()
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      close()
    }
    const onScroll = () => close()
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onScroll)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onScroll)
    }
  }, [open])

  const hide = () => {
    if (!pinned) setOpen(false)
  }

  const tipStyle = {
    left: pos?.left ?? 0,
    top: pos?.top ?? 0,
    visibility: pos ? 'visible' : 'hidden',
    '--help-arrow-x': `${pos?.arrowX ?? 0}px`,
  } as CSSProperties

  return (
    <>
      <button
        ref={buttonRef}
        type="button"
        className={styles.helpBtn}
        data-open={open}
        aria-label={label}
        onMouseEnter={() => {
          if (!pinned) setOpen(true)
        }}
        onMouseLeave={hide}
        onFocus={() => {
          if (!pinned) setOpen(true)
        }}
        onBlur={hide}
        onClick={(event) => {
          event.preventDefault()
          event.stopPropagation()
          if (pinned) {
            setPinned(false)
            setOpen(false)
          } else {
            setPinned(true)
            setOpen(true)
          }
        }}
      >
        <CircleHelp size={13} strokeWidth={1.9} aria-hidden="true" />
      </button>
      {open
        ? createPortal(
            <div
              ref={tipRef}
              className={styles.helpTip}
              role="tooltip"
              data-placement={pos?.placement ?? 'top'}
              style={tipStyle}
            >
              {text}
            </div>,
            document.body,
          )
        : null}
    </>
  )
}

interface ModelContextMenuProps {
  x: number
  y: number
  modelId: string
  testing: boolean
  canTest: boolean
  onTest: () => void
  onCopy: () => void
  onSettings: () => void
  onClose: () => void
}

function ModelContextMenu({
  x,
  y,
  modelId,
  testing,
  canTest,
  onTest,
  onCopy,
  onSettings,
  onClose,
}: ModelContextMenuProps) {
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
    const onScroll = () => onClose()
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onScroll)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onScroll)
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
      <button
        type="button"
        className={styles.ctxItem}
        role="menuitem"
        disabled={testing || !canTest}
        onClick={onTest}
      >
        <Play size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>{testing ? '测试中…' : '测试此模型'}</span>
      </button>
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onCopy}>
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>复制模型 ID</span>
      </button>
      <div className={styles.ctxSep} role="separator" />
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onSettings}>
        <SlidersHorizontal size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>模型高级设置</span>
      </button>
    </div>
  )
}

export function ProviderDialog({
  open,
  provider,
  onClose,
  onSaved,
}: ProviderDialogProps) {
  const { showToast } = useToast()
  const isSubscription = provider?.authMode === 'subscription'
  const faviconSrc = useProviderFavicon(provider)

  const [providerId, setProviderId] = useState('')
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
  const [testing, setTesting] = useState(false)
  const [detecting, setDetecting] = useState(false)
  const [testStates, setTestStates] = useState<Record<string, TestState>>({})
  const [newKeys, setNewKeys] = useState<DraftKey[]>([])
  const [removedKeyIndexes, setRemovedKeyIndexes] = useState<number[]>([])
  const [addKeyOpen, setAddKeyOpen] = useState(false)
  const [newKeyValue, setNewKeyValue] = useState('')
  const [newKeyVisible, setNewKeyVisible] = useState(false)
  const [headersRows, setHeadersRows] = useState<HeaderRow[]>([])
  const [extraBodyText, setExtraBodyText] = useState('')
  const [clientIdentity, setClientIdentity] = useState<ClientIdentity>('passthrough')
  const [advancedOpen, setAdvancedOpen] = useState(false)
  const [mappings, setMappings] = useState<MappingRow[]>([])
  const [modelConfigs, setModelConfigs] = useState<Record<string, ModelConfigDraft>>({})
  const [modelSettingsId, setModelSettingsId] = useState<string | null>(null)
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null)
  const [submitting, setSubmitting] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteArmed, setDeleteArmed] = useState(false)
  const [invalidField, setInvalidField] = useState<InvalidField>(null)

  const nextRowKey = useRef(0)
  const idInputRef = useRef<HTMLInputElement>(null)
  const urlInputRef = useRef<HTMLInputElement>(null)
  const keyInputRef = useRef<HTMLInputElement>(null)
  const modelSheetRef = useRef<HTMLDivElement>(null)
  const protocolLabelId = useId()

  const protocolMeta = PROTOCOL_META[protocol]
  const activeUrl = baseUrls[protocol] ?? ''

  useEffect(() => {
    if (!open) return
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
      setSelectedModels(cleanModelIds(provider.modelNames ?? []))
      const drafts: Record<string, ModelConfigDraft> = {}
      for (const [modelId, settings] of Object.entries(provider.modelSettings ?? {})) {
        drafts[modelId] = draftFromApi(settings, modelId)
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
      setSelectedModels([])
      setModelConfigs({})
      setMappings([])
      setHeadersRows([])
      setExtraBodyText('')
      setClientIdentity('passthrough')
    }
    setFetchedModels([])
    setExtraModels([])
    setModelFilter('')
    setManualModel('')
    setFetching(false)
    setTesting(false)
    setDetecting(false)
    setTestStates({})
    setNewKeys([])
    setRemovedKeyIndexes([])
    setAddKeyOpen(false)
    setNewKeyValue('')
    setNewKeyVisible(false)
    setAdvancedOpen(false)
    setModelSettingsId(null)
    setContextMenu(null)
    setSubmitting(false)
    setDeleting(false)
    setDeleteArmed(false)
    setInvalidField(null)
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
      const groups = [...families.entries()].sort(
        (a, b) => groupRank(a[0]) - groupRank(b[0]) || a[0].localeCompare(b[0]),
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
    (modelId: string, updater: (current: ModelConfigDraft) => ModelConfigDraft) => {
      setModelConfigs((prev) => {
        const current = prev[modelId] ?? defaultModelConfig(modelId)
        return { ...prev, [modelId]: updater(current) }
      })
    },
    [],
  )

  const openModelSettings = useCallback((modelId: string) => {
    setContextMenu(null)
    setModelConfigs((prev) => {
      if (prev[modelId]) return prev
      return { ...prev, [modelId]: defaultModelConfig(modelId) }
    })
    setModelSettingsId(modelId)
  }, [])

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
    if (testing || detecting) return
    const models = cleanModelIds(targets)
    if (models.length === 0) {
      showToast('warn', '请先选择至少一个模型')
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

    setTesting(true)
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
        const result: TestProviderModelResult = await testProviderModel({
          id: provider?.id,
          protocol,
          baseUrl: urlResult.value,
          ...extras,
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
      }
    })

    setTesting(false)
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

  const toggleConfigMulti = (modelId: string, field: ModelConfigMultiField, value: string) => {
    updateModelConfig(modelId, (current) => {
      const list = current[field]
      const next = list.includes(value)
        ? list.filter((item) => item !== value)
        : [...list, value]
      return { ...current, [field]: next }
    })
  }

  const updateConfigNumber = (modelId: string, field: ModelConfigNumberField, raw: string) => {
    if (field === 'contextWindow' || field === 'maxOutput') {
      const digits = raw.replace(/\D/g, '')
      updateModelConfig(modelId, (current) => ({ ...current, [field]: digits }))
      return
    }
    if (!PRICE_RE.test(raw)) return
    updateModelConfig(modelId, (current) => ({ ...current, [field]: raw }))
  }

  const buildPayload = ():
    | { kind: 'create'; input: CreateProviderInput }
    | { kind: 'update'; input: UpdateProviderInput }
    | null => {
    const trimmedId = providerId.trim()
    if (!trimmedId) {
      setInvalidField('id')
      idInputRef.current?.focus()
      showToast('error', '请填写供应商标识 ID')
      return null
    }
    if (!ID_RE.test(trimmedId)) {
      setInvalidField('id')
      idInputRef.current?.focus()
      showToast('error', 'ID 仅支持小写字母、数字、点、下划线和连字符')
      return null
    }
    const trimmedName = name.trim()
    if (!trimmedName) {
      setInvalidField('name')
      document.getElementById('nameInput')?.focus()
      showToast('error', '请填写供应商名称')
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

    const mapResult = collectModelMap(mappings)
    if (!mapResult.ok) {
      showToast('error', mapResult.error)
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

    const apiModelSettings: Record<string, ApiModelSettings> = {}
    for (const [modelId, draft] of Object.entries(modelConfigs)) {
      if (!hasMeaningfulConfig(draft)) continue
      const validation = validateModelConfigDraft(modelId, draft)
      if (validation) {
        setModelSettingsId(modelId)
        showToast('error', validation)
        return null
      }
      apiModelSettings[modelId] = toApiModelSettings(draft)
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
      modelMap: mapResult.value,
      modelSettings: apiModelSettings,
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
    ? (modelConfigs[modelSettingsId] ?? defaultModelConfig(modelSettingsId))
    : null

  const renderChoiceGroup = (
    modelId: string,
    field: ModelConfigMultiField,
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

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className={styles.backdrop} />
        <Dialog.Content
          className={styles.modal}
          aria-describedby={undefined}
          onOpenAutoFocus={(event) => {
            event.preventDefault()
            idInputRef.current?.focus()
          }}
          onEscapeKeyDown={(event) => {
            if (contextMenu) {
              event.preventDefault()
              setContextMenu(null)
              return
            }
            if (modelSettingsId) {
              event.preventDefault()
              closeModelSettings()
            }
          }}
        >
          <div className={styles.header}>
            <div className={styles.headerMain}>
              <span
                className={styles.avatar}
                aria-hidden="true"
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
              </span>
              <div className={styles.titleWrap}>
                <Dialog.Title className={styles.title}>
                  {provider ? '编辑供应商' : '添加供应商'}
                </Dialog.Title>
                <p className={styles.subtitle}>
                  {providerId.trim() || '未设置 ID'} / {name.trim() || '未命名供应商'} ·{' '}
                  {PROTOCOL_LABELS[protocol]}
                </p>
              </div>
            </div>
            <div className={styles.headerActions}>
              <div className={styles.enabledToggle}>
                <span className={styles.enabledLabel}>{enabled ? '已启用' : '未启用'}</span>
                <Toggle
                  checked={enabled}
                  onChange={() => setEnabled((value) => !value)}
                  label="启用供应商"
                />
              </div>
              <span className={styles.divider} aria-hidden="true" />
              <Dialog.Close asChild>
                <button type="button" className={styles.close} aria-label="关闭弹窗">
                  <X size={18} strokeWidth={1.8} aria-hidden="true" />
                </button>
              </Dialog.Close>
            </div>
          </div>

          <form onSubmit={handleSubmit} className={styles.form}>
            <div className={styles.body} id="sheetBody">
              <section className={styles.formSection}>
                <div className={styles.sectionHead}>
                  <div className={styles.sectionTitleGroup}>
                    <h3 className={styles.sectionTitle}>连接配置</h3>
                    <HelpTip text="上游服务的基础信息" label="连接配置说明" />
                  </div>
                </div>

                <div className={`${styles.grid2} ${styles.gridIdentity}`}>
                  <div className={styles.field}>
                    <div className={styles.labelWithHelp}>
                      <label className={styles.label} htmlFor="providerIdInput">
                        ID
                      </label>
                      <HelpTip
                        text="唯一标识，用于模型引用，如 deepseek/deepseek-chat"
                        label="ID 说明"
                      />
                    </div>
                    <input
                      ref={idInputRef}
                      id="providerIdInput"
                      className={styles.input}
                      data-invalid={invalidField === 'id'}
                      value={providerId}
                      onChange={(event) => {
                        setProviderId(event.target.value)
                        setInvalidField(null)
                      }}
                      placeholder="例如：deepseek"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </div>
                  <div className={styles.field}>
                    <label className={styles.label} htmlFor="nameInput">
                      名称
                    </label>
                    <input
                      id="nameInput"
                      className={styles.input}
                      data-invalid={invalidField === 'name'}
                      value={name}
                      onChange={(event) => {
                        setName(event.target.value)
                        setInvalidField(null)
                      }}
                      placeholder="例如：DeepSeek"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </div>
                </div>

                <div className={styles.field}>
                  <div className={styles.labelWithHelp}>
                    <span id={protocolLabelId} className={styles.label}>
                      协议与 Base URL
                    </span>
                    <HelpTip
                      text={`每个协议独立保存地址。${protocolMeta.hint}`}
                      label="协议与 Base URL 说明"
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
                      <input
                        ref={urlInputRef}
                        id="baseUrlInput"
                        className={styles.endpointUrlInput}
                        value={activeUrl}
                        onChange={(event) => {
                          const value = event.target.value
                          setBaseUrls((prev) => ({ ...prev, [protocol]: value }))
                          setInvalidField(null)
                        }}
                        placeholder={protocolMeta.placeholder}
                        autoComplete="off"
                        spellCheck={false}
                        aria-label={`${PROTOCOL_LABELS[protocol]} Base URL`}
                      />
                      {!isSubscription ? (
                        <button
                          type="button"
                          id="detectBtn"
                          className={styles.endpointDetect}
                          onClick={() => void handleDetectProtocol()}
                          disabled={detecting || fetching || testing}
                        >
                          {detecting ? (
                            <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                          ) : (
                            <Radar size={12} aria-hidden="true" />
                          )}
                          {detecting ? '检测中…' : '检测协议'}
                        </button>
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
                      <HelpTip
                        text="多个密钥按请求轮询，失败时自动切换；已保存的密钥不会回显明文。"
                        label="API 密钥说明"
                      />
                    </div>
                  </div>
                  <div className={styles.keyList}>
                    {savedKeys.map(({ preview, index }) => (
                      <div key={`saved-${index}`} className={styles.keyRow}>
                        <KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />
                        <code className={styles.keyValue}>{preview}</code>
                        <div className={styles.keyActions}>
                          <button
                            type="button"
                            className={styles.iconBtn}
                            onClick={() => removeSavedKey(index)}
                            aria-label={`移除已保存密钥 ${index + 1}`}
                            title="移除密钥"
                          >
                            <X size={14} strokeWidth={1.8} aria-hidden="true" />
                          </button>
                        </div>
                      </div>
                    ))}
                    {newKeys.map((item) => (
                      <div key={`draft-${item.key}`} className={styles.keyRow}>
                        <KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />
                        <code className={styles.keyValue}>
                          {item.revealed ? item.value : maskDraftKey(item.value)}
                        </code>
                        <span className={styles.keyBadge}>待保存</span>
                        <div className={styles.keyActions}>
                          <button
                            type="button"
                            className={styles.iconBtn}
                            onClick={() => toggleDraftKey(item.key)}
                            aria-label={item.revealed ? '隐藏密钥' : '显示密钥'}
                            title={item.revealed ? '隐藏密钥' : '显示密钥'}
                          >
                            {item.revealed ? (
                              <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                            ) : (
                              <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                            )}
                          </button>
                          <button
                            type="button"
                            className={styles.iconBtn}
                            onClick={() => void handleCopyDraftKey(item.value)}
                            aria-label="复制密钥"
                            title="复制密钥"
                          >
                            <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
                          </button>
                          <button
                            type="button"
                            className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                            onClick={() => removeDraftKey(item.key)}
                            aria-label="移除密钥"
                            title="移除密钥"
                          >
                            <Trash2 size={14} strokeWidth={1.8} aria-hidden="true" />
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                  <button
                    type="button"
                    className={styles.keyAddTrigger}
                    hidden={addKeyOpen}
                    onClick={openKeyInput}
                  >
                    <Plus size={14} strokeWidth={1.9} aria-hidden="true" />
                    添加密钥
                  </button>
                  <div className={styles.keyAddRow} hidden={!addKeyOpen}>
                    <div className={styles.keyAddInput}>
                      <KeyRound size={14} className={styles.keyIcon} aria-hidden="true" />
                      <input
                        ref={keyInputRef}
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
                      <button
                        type="button"
                        className={styles.iconBtn}
                        onClick={() => setNewKeyVisible((value) => !value)}
                        aria-label={newKeyVisible ? '隐藏密钥' : '显示密钥'}
                        title={newKeyVisible ? '隐藏密钥' : '显示密钥'}
                      >
                        {newKeyVisible ? (
                          <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                        ) : (
                          <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                        )}
                      </button>
                    </div>
                    <button
                      type="button"
                      className={`${styles.btn} ${styles.btnSubtle} ${styles.btnSmall}`}
                      onClick={addKeysFromInput}
                    >
                      添加
                    </button>
                    <button
                      type="button"
                      className={styles.iconBtn}
                      onClick={closeKeyInput}
                      aria-label="收起输入框"
                      title="收起"
                    >
                      <X size={14} strokeWidth={1.8} aria-hidden="true" />
                    </button>
                  </div>
                </section>
              ) : null}

              <section className={styles.formSection} id="modelsSection">
                <div className={styles.sectionHead}>
                  <div className={styles.sectionTitleGroup}>
                    <h3 className={styles.sectionTitle}>模型</h3>
                    <span className={styles.countBadge}>{selectedModels.length}</span>
                    <HelpTip
                      text="已选模型会暴露给客户端；也可手动添加模型 ID。右键模型可测试、复制 ID 或打开高级设置。"
                      label="模型说明"
                    />
                  </div>
                  {!isSubscription ? (
                    <div className={styles.sectionActions}>
                      <button
                        type="button"
                        className={`${styles.btn} ${styles.btnChip}`}
                        onClick={() => void handleFetchModels()}
                        disabled={fetching || testing || detecting}
                      >
                        {fetching ? (
                          <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                        ) : (
                          <RefreshCw size={13} aria-hidden="true" />
                        )}
                        {fetching ? '获取中…' : '获取模型'}
                      </button>
                      <button
                        type="button"
                        className={`${styles.btn} ${styles.btnChip}`}
                        onClick={() => void runModelTests(selectedModels, false)}
                        disabled={testing || fetching || detecting}
                      >
                        {testing ? (
                          <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                        ) : (
                          <Activity size={13} aria-hidden="true" />
                        )}
                        {testing ? '测试中…' : '测试模型'}
                      </button>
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
                      <div className={styles.miniSearch}>
                        <Search size={12} aria-hidden="true" />
                        <input
                          value={modelFilter}
                          onChange={(event) => setModelFilter(event.target.value)}
                          placeholder="筛选模型"
                          aria-label="筛选模型"
                          spellCheck={false}
                        />
                      </div>
                      <button
                        type="button"
                        className={styles.textAction}
                        onClick={selectAllModels}
                      >
                        全选
                      </button>
                      <button type="button" className={styles.textAction} onClick={clearModels}>
                        清空
                      </button>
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
                    <div className={styles.modelAddInput}>
                      <Plus size={14} aria-hidden="true" />
                      <input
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
                    </div>
                    <button
                      type="button"
                      className={`${styles.btn} ${styles.btnSubtle} ${styles.btnSmall}`}
                      onClick={addManualModel}
                    >
                      添加
                    </button>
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
                    <HelpTip
                      text="客户端标识、自定义请求头、额外请求体；模型映射在模型的右键「模型高级设置」中配置。"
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
                  <div className={styles.advancedBody} id="advancedBody">
                    <div className={styles.advancedBlock}>
                      <div className={styles.blockHead}>
                        <span className={styles.blockTitle}>客户端标识</span>
                      </div>
                      <div
                        className={styles.clientIdentityGrid}
                        role="radiogroup"
                        aria-label="客户端标识"
                      >
                        {CLIENT_IDENTITY_OPTIONS.map((option) => (
                          <label
                            key={option.value}
                            className={`${styles.clientIdentityOption} ${
                              clientIdentity === option.value ? styles.clientIdentityActive : ''
                            }`}
                          >
                            <input
                              type="radio"
                              name="clientIdentity"
                              value={option.value}
                              checked={clientIdentity === option.value}
                              onChange={() => setClientIdentity(option.value)}
                            />
                            <span className={styles.clientIdentityText}>
                              <strong>{option.label}</strong>
                              <em title={option.sample}>{option.sample}</em>
                            </span>
                          </label>
                        ))}
                      </div>
                      <p className={styles.clientIdentityHint}>
                        透传时发送调用方 Agent 的 User-Agent；选择客户端时固定发送对应客户端的
                        User-Agent。自定义请求头中的 User-Agent 优先。
                      </p>
                    </div>
                    <div className={styles.advancedBlock}>
                      <div className={styles.blockHead}>
                        <span className={styles.blockTitle}>自定义请求头</span>
                        <button
                          type="button"
                          className={styles.textAction}
                          onClick={() =>
                            setHeadersRows((rows) => [
                              ...rows,
                              { key: nextRowKey.current++, name: '', value: '' },
                            ])
                          }
                        >
                          <Plus size={12} aria-hidden="true" />
                          添加请求头
                        </button>
                      </div>
                      {headersRows.length === 0 ? (
                        <div className={styles.emptyRow}>暂未配置自定义请求头</div>
                      ) : (
                        <div className={styles.headerRows}>
                          {headersRows.map((row) => (
                            <div key={row.key} className={styles.editRow}>
                              <input
                                className={`${styles.input} ${styles.inputSmall}`}
                                value={row.name}
                                onChange={(event) =>
                                  updateHeaderRow(row.key, { name: event.target.value })
                                }
                                placeholder="请求头名称"
                                aria-label="请求头名称"
                                spellCheck={false}
                              />
                              <input
                                className={`${styles.input} ${styles.inputSmall}`}
                                value={row.value}
                                onChange={(event) =>
                                  updateHeaderRow(row.key, { value: event.target.value })
                                }
                                placeholder="请求头值"
                                aria-label="请求头值"
                                spellCheck={false}
                              />
                              <button
                                type="button"
                                className={styles.iconBtn}
                                onClick={() =>
                                  setHeadersRows((rows) =>
                                    rows.filter((item) => item.key !== row.key),
                                  )
                                }
                                aria-label="删除请求头"
                              >
                                <X size={14} strokeWidth={1.8} aria-hidden="true" />
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                    <div className={styles.advancedBlock}>
                      <div className={styles.blockHead}>
                        <span className={styles.blockTitle}>额外请求体</span>
                      </div>
                      <textarea
                        className={styles.textarea}
                        value={extraBodyText}
                        onChange={(event) => setExtraBodyText(event.target.value)}
                        placeholder={'{\n  "service_tier": "flex"\n}'}
                        rows={3}
                        spellCheck={false}
                        aria-label="额外请求体 JSON"
                      />
                    </div>
                  </div>
                ) : null}
              </section>
            </div>

            <div className={styles.footer}>
              <div className={styles.footLeft}>
                {provider ? (
                  <button
                    type="button"
                    className={styles.deleteBtn}
                    data-armed={deleteArmed}
                    onClick={() => void handleDelete()}
                    disabled={submitting || deleting}
                  >
                    <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                    {deleting ? '删除中…' : deleteArmed ? '确认删除？' : '删除供应商'}
                  </button>
                ) : null}
              </div>
              <div className={styles.footRight}>
                <Dialog.Close asChild>
                  <button type="button" className={styles.btnGhost}>
                    取消
                  </button>
                </Dialog.Close>
                <button
                  type="submit"
                  className={styles.btnPrimary}
                  disabled={submitting || deleting || fetching || testing || detecting}
                >
                  {submitting ? '保存中…' : provider ? '保存修改' : '添加供应商'}
                </button>
              </div>
            </div>
          </form>

          {contextMenu ? (
            <ModelContextMenu
              x={contextMenu.x}
              y={contextMenu.y}
              modelId={contextMenu.modelId}
              testing={testing}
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

          <Dialog.Root
            open={modelSettingsId !== null}
            onOpenChange={(nextOpen) => {
              if (!nextOpen) closeModelSettings()
            }}
          >
            {modelSettingsId && activeConfig ? (
              <Dialog.Portal>
                <Dialog.Overlay className={styles.modelBackdrop} />
                <Dialog.Content
                  ref={modelSheetRef}
                  className={styles.modelSheet}
                  aria-describedby={undefined}
                  tabIndex={-1}
                  onOpenAutoFocus={(event) => {
                    event.preventDefault()
                    modelSheetRef.current?.focus()
                  }}
                >
                  <header className={styles.msHead}>
                    <div className={styles.msHeadLeft}>
                      <span className={styles.msIcon} aria-hidden="true">
                        <SlidersHorizontal size={16} strokeWidth={1.8} />
                      </span>
                      <div className={styles.msTitleWrap}>
                        <Dialog.Title className={styles.msTitle}>模型高级设置</Dialog.Title>
                        <p className={styles.msSub}>
                          {modelSettingsId} · {modelGroupFor(modelSettingsId)}
                        </p>
                      </div>
                    </div>
                    <Dialog.Close asChild>
                      <button type="button" className={styles.msDone} id="modelSettingsDone">
                        完成
                      </button>
                    </Dialog.Close>
                  </header>

                  <div className={styles.msBody} id="modelSettingsBody">
                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>上下文与输出</span>
                          <HelpTip text="留空时使用默认配置" label="上下文与输出说明" />
                        </div>
                      </div>
                      <div className={styles.msGrid2}>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>上下文窗口</span>
                          <span className={styles.msInputWrap}>
                            <input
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
                            />
                            <span className={styles.msUnit}>tokens</span>
                          </span>
                        </label>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>最大输出</span>
                          <span className={styles.msInputWrap}>
                            <input
                              id="msMaxOutputInput"
                              value={activeConfig.maxOutput}
                              onChange={(event) =>
                                updateConfigNumber(modelSettingsId, 'maxOutput', event.target.value)
                              }
                              inputMode="numeric"
                              placeholder="如 8192"
                              autoComplete="off"
                            />
                            <span className={styles.msUnit}>tokens</span>
                          </span>
                        </label>
                      </div>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>价格</span>
                          <HelpTip text="每百万 tokens 单价（USD）" label="价格说明" />
                        </div>
                      </div>
                      <div className={styles.msGrid2}>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>输入价格</span>
                          <span className={styles.msInputWrap}>
                            <span className={styles.msPrefix}>$</span>
                            <input
                              id="msPriceInput"
                              value={activeConfig.priceInput}
                              onChange={(event) =>
                                updateConfigNumber(modelSettingsId, 'priceInput', event.target.value)
                              }
                              inputMode="decimal"
                              placeholder="0.00"
                              autoComplete="off"
                            />
                            <span className={styles.msUnit}>/ 1M</span>
                          </span>
                        </label>
                        <label className={styles.msField}>
                          <span className={styles.msFieldLabel}>输出价格</span>
                          <span className={styles.msInputWrap}>
                            <span className={styles.msPrefix}>$</span>
                            <input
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
                            />
                            <span className={styles.msUnit}>/ 1M</span>
                          </span>
                        </label>
                      </div>
                    </section>

                    <section className={styles.msSection}>
                      <div className={styles.msSectionHead}>
                        <div className={styles.msLabelRow}>
                          <span className={styles.msLabel}>输入类型</span>
                          <HelpTip text="模型可接收的内容类型" label="输入类型说明" />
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
                          <HelpTip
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
                          <HelpTip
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
                          <HelpTip
                            text="将客户端请求的模型别名映射到当前模型"
                            label="模型映射说明"
                          />
                        </div>
                        <button
                          type="button"
                          id="msAddMappingBtn"
                          className={styles.textAction}
                          onClick={addMapping}
                        >
                          <Plus size={12} aria-hidden="true" />
                          添加映射
                        </button>
                      </div>
                      <div className={styles.msMapList} id="msMappingList">
                        {mappingRows.length === 0 ? (
                          <div className={styles.msEmpty}>
                            当前模型暂无映射。添加后，客户端可用别名请求该模型。
                          </div>
                        ) : (
                          mappingRows.map((row) => (
                            <div key={row.key} className={styles.msMapRow}>
                              <input
                                id={`mapping-alias-${row.key}`}
                                className={`${styles.input} ${styles.msMapInput}`}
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
                              <button
                                type="button"
                                className={styles.iconBtn}
                                onClick={() => removeMapping(row.key)}
                                title="移除映射"
                                aria-label="移除映射"
                              >
                                <X size={14} strokeWidth={1.8} aria-hidden="true" />
                              </button>
                            </div>
                          ))
                        )}
                      </div>
                    </section>
                  </div>
                </Dialog.Content>
              </Dialog.Portal>
            ) : null}
          </Dialog.Root>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
