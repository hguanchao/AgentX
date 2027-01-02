import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import {
  fetchAgents,
  fetchCapabilities,
  updateCapabilities,
  type CapabilitiesConfigView,
  type CapabilitiesUpdateInput,
  type CapabilityModelOption,
  type CapabilityTarget,
  type NativeSearchMode,
  type SearchApiKind,
  type SearchApiUpdate,
  type SearchApiView,
  type SearchPreference,
  type SearchProviderChoice,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { Section, Segmented, SettingsSelect } from '@/components/SettingsControls'
import { Button, Input, Switch, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import {
  CapabilityModelPicker,
  modelSupportsCapability,
  type CapabilityModelKind,
} from './CapabilityModelPicker'
import viewStyles from './SettingsView.module.css'
import styles from './SettingsCapabilitiesSection.module.css'

interface Props {
  gatewayUrl: string
}

interface SearchApiDraft extends SearchApiView {
  newKeys: string
  clearApiKeys: boolean
}

interface Draft {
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
    apis: SearchApiDraft[]
  }
}

function toDraft(config: CapabilitiesConfigView): Draft {
  return {
    ...config,
    search: {
      ...config.search,
      apis: config.search.apis.map((api) => ({
        ...api,
        newKeys: '',
        clearApiKeys: false,
      })),
    },
  }
}

const API_KINDS: Array<{ value: SearchApiKind; label: string; defaultName: string; placeholder: string }> = [
  {
    value: 'tavily',
    label: 'Tavily',
    defaultName: 'Tavily',
    placeholder: 'API 地址，留空使用 https://api.tavily.com',
  },
  {
    value: 'brave',
    label: 'Brave Search',
    defaultName: 'Brave Search',
    placeholder: 'API 地址，留空使用 https://api.search.brave.com/res/v1',
  },
  {
    value: 'exa',
    label: 'Exa',
    defaultName: 'Exa',
    placeholder: 'API 地址，留空使用 https://api.exa.ai',
  },
  {
    value: 'searxng',
    label: 'SearXNG',
    defaultName: 'SearXNG',
    placeholder: 'SearXNG 实例地址，例如 https://searx.example.com',
  },
]

const RESOLUTION_OPTIONS = ['auto', '1024x1024', '1024x1536', '1536x1024', '1280x720', '720x1280']
const TIMEOUT_OPTIONS = [
  { value: 300, label: '5 分钟' },
  { value: 600, label: '10 分钟' },
  { value: 900, label: '15 分钟' },
  { value: 1800, label: '30 分钟' },
  { value: 3600, label: '60 分钟' },
]
const RESULT_COUNT_OPTIONS = [3, 6, 10, 15, 20]

function createSearchApiId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return `search-${crypto.randomUUID().replace(/-/g, '').slice(0, 8)}`
  }
  return `search-${Math.random().toString(36).slice(2, 10)}`
}

function parseApiKeys(raw: string): string[] {
  return raw
    .split(/[\n,]/)
    .map((key) => key.trim())
    .filter(Boolean)
}

function validateSearchApiUrl(raw: string): string | null {
  const value = raw.trim()
  if (!value) return null
  try {
    const url = new URL(value)
    if ((url.protocol !== 'http:' && url.protocol !== 'https:') || !url.hostname) {
      return '地址需为 http/https 地址'
    }
    return null
  } catch {
    return '地址需为 http/https 地址'
  }
}

function validateSearchApiKeys(raw: string): string | null {
  if (parseApiKeys(raw).some((key) => /[\u0000-\u001f\u007f]/.test(key))) {
    return 'API Key 不能包含控制字符'
  }
  return null
}

function searchApiValidation(api: SearchApiDraft): {
  baseUrl: string | null
  newKeys: string | null
} {
  return {
    baseUrl: validateSearchApiUrl(api.baseUrl),
    newKeys: validateSearchApiKeys(api.newKeys),
  }
}

function hasSearchApiValidationError(draft: Draft): boolean {
  return draft.search.apis.some((api) => {
    const errors = searchApiValidation(api)
    return errors.baseUrl !== null || errors.newKeys !== null
  })
}

function buildCapabilitiesPayload(draft: Draft): CapabilitiesUpdateInput {
  const apis: SearchApiUpdate[] = draft.search.apis.map((api) => {
    const keys = parseApiKeys(api.newKeys)
    return {
      id: api.id,
      kind: api.kind,
      name: api.name,
      baseUrl: api.baseUrl,
      enabled: api.enabled,
      ...(keys.length > 0 ? { apiKeys: keys } : {}),
      ...(api.clearApiKeys ? { clearApiKeys: true } : {}),
    }
  })
  return {
    vision: draft.vision,
    image: draft.image,
    video: draft.video,
    speechToText: draft.speechToText,
    textToSpeech: draft.textToSpeech,
    imageResolution: draft.imageResolution,
    imageTimeoutSecs: draft.imageTimeoutSecs,
    search: {
      prefer: draft.search.prefer,
      provider: draft.search.provider,
      nativeModels: draft.search.nativeModels,
      resultCount: draft.search.resultCount,
      webContentLimit: draft.search.webContentLimit,
      apis,
    },
  }
}

function providerChoiceToSelect(value: SearchProviderChoice): string {
  if (value === 'auto' || value === 'off') return value
  return `provider:${value.provider}`
}

function selectToProviderChoice(value: string): SearchProviderChoice {
  if (value === 'auto' || value === 'off') return value
  return { provider: value.slice('provider:'.length) }
}

function CapabilityModelRow({
  label,
  hint,
  capability,
  capabilityLabel,
  value,
  options,
  offNote,
  onChange,
}: {
  label: string
  hint: string
  capability: CapabilityModelKind
  capabilityLabel: string
  value: CapabilityTarget
  options: CapabilityModelOption[]
  offNote: string
  onChange: (value: CapabilityTarget) => void
}) {
  const selected = typeof value === 'object' ? value.model : ''
  const missing =
    Boolean(selected) &&
    !options.some(
      (option) => option.value === selected && modelSupportsCapability(option, capability),
    )
  return (
    <div className={viewStyles.row}>
      <div className={viewStyles.label}>
        {label}
        <small>{hint}</small>
        {missing ? (
          <small className={styles.invalidHint}>
            当前所选 {selected} 已失效或未标记{capabilityLabel}能力，请重新选择
          </small>
        ) : null}
      </div>
      <div className={viewStyles.control}>
        <CapabilityModelPicker
          label={label}
          capability={capability}
          capabilityLabel={capabilityLabel}
          value={value}
          options={options}
          offNote={offNote}
          onChange={onChange}
        />
      </div>
    </div>
  )
}

export function SettingsCapabilitiesSection({ gatewayUrl }: Props) {
  const { showToast } = useToast()
  const [draft, setDraft] = useState<Draft | null>(null)
  const [models, setModels] = useState<CapabilityModelOption[]>([])
  const [mcpAgents, setMcpAgents] = useState<string[]>([])
  const [loading, setLoading] = useState(true)
  const [loadError, setLoadError] = useState<string | null>(null)
  const draftRef = useRef<Draft | null>(null)
  const saveTimerRef = useRef<number | null>(null)
  const savingRef = useRef(false)
  const pendingSaveRef = useRef(false)
  const lastSavedRef = useRef('')

  const applyResponse = useCallback(
    (config: CapabilitiesConfigView, modelOptions: CapabilityModelOption[]) => {
      const next = toDraft(config)
      draftRef.current = next
      setDraft(next)
      setModels(modelOptions)
      lastSavedRef.current = JSON.stringify(buildCapabilitiesPayload(next))
    },
    [],
  )

  const load = useCallback(async () => {
    setLoading(true)
    setLoadError(null)
    try {
      const response = await fetchCapabilities()
      applyResponse(response.config, response.models)
    } catch (err) {
      setLoadError(errorText(err))
    } finally {
      setLoading(false)
    }
  }, [applyResponse])

  useEffect(() => {
    void load()
  }, [load])

  useEffect(() => {
    let cancelled = false
    const loadInstalledAgents = () => {
      fetchAgents()
        .then((list) => {
          if (cancelled) return
          setMcpAgents(list.filter((agent) => agent.mcpInstalled).map((agent) => agent.name))
        })
        .catch(() => {
          // Agent 列表暂不可用时保留上次结果，不影响模型能力设置。
        })
    }
    loadInstalledAgents()
    window.addEventListener('focus', loadInstalledAgents)
    return () => {
      cancelled = true
      window.removeEventListener('focus', loadInstalledAgents)
    }
  }, [])

  useEffect(
    () => () => {
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current)
        saveTimerRef.current = null
        // Flush a pending debounced edit instead of dropping it on navigation.
        void saveNow()
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  )

  const applyDraft = (next: Draft) => {
    draftRef.current = next
    setDraft(next)
  }

  async function saveNow() {
    const current = draftRef.current
    if (!current || hasSearchApiValidationError(current)) return
    const payload = buildCapabilitiesPayload(current)
    const signature = JSON.stringify(payload)
    if (signature === lastSavedRef.current) return
    if (savingRef.current) {
      pendingSaveRef.current = true
      return
    }
    savingRef.current = true
    const snapshot = current
    try {
      const response = await updateCapabilities(payload)
      setModels(response.models)
      const serverDraft = toDraft(response.config)
      lastSavedRef.current = JSON.stringify(buildCapabilitiesPayload(serverDraft))
      const latest = draftRef.current
      if (!latest) return
      if (JSON.stringify(latest) === JSON.stringify(snapshot)) {
        applyDraft(serverDraft)
      } else {
        const snapshotById = new Map(snapshot.search.apis.map((api) => [api.id, api]))
        const serverById = new Map(response.config.search.apis.map((api) => [api.id, api]))
        const mergedApis = latest.search.apis.map((api) => {
          const saved = serverById.get(api.id)
          const snap = snapshotById.get(api.id)
          if (!saved || !snap) return api
          return {
            ...api,
            apiKeyPreviews: saved.apiKeyPreviews,
            apiKeyCount: saved.apiKeyCount,
            newKeys: snap.newKeys === api.newKeys ? '' : api.newKeys,
            clearApiKeys: snap.clearApiKeys === api.clearApiKeys ? false : api.clearApiKeys,
          }
        })
        applyDraft({ ...latest, search: { ...latest.search, apis: mergedApis } })
        pendingSaveRef.current = true
      }
      showToast('success', '模型能力已保存，立即生效')
    } catch (err) {
      showToast('error', `模型能力保存失败：${errorText(err)}`)
    } finally {
      savingRef.current = false
      if (pendingSaveRef.current) {
        pendingSaveRef.current = false
        void saveNow()
      }
    }
  }

  const scheduleSave = (delay = 0) => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current)
      saveTimerRef.current = null
    }
    if (delay <= 0) {
      void saveNow()
      return
    }
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null
      void saveNow()
    }, delay)
  }

  const flushSave = () => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current)
      saveTimerRef.current = null
    }
    void saveNow()
  }

  const patchDraft = (patch: Partial<Draft>, delay = 0) => {
    const current = draftRef.current
    if (!current) return
    applyDraft({ ...current, ...patch })
    scheduleSave(delay)
  }

  const patchSearch = (patch: Partial<Draft['search']>, delay = 0) => {
    const current = draftRef.current
    if (!current) return
    applyDraft({ ...current, search: { ...current.search, ...patch } })
    scheduleSave(delay)
  }

  const addApi = () => {
    const current = draftRef.current
    if (!current) return
    const kind = API_KINDS[0]!
    const api: SearchApiDraft = {
      id: createSearchApiId(),
      kind: kind.value,
      name: kind.defaultName,
      baseUrl: '',
      enabled: true,
      apiKeyPreviews: [],
      apiKeyCount: 0,
      newKeys: '',
      clearApiKeys: false,
    }
    applyDraft({
      ...current,
      search: { ...current.search, apis: [...current.search.apis, api] },
    })
    scheduleSave(0)
  }

  const updateApi = (index: number, patch: Partial<SearchApiDraft>, delay = 0) => {
    const current = draftRef.current
    if (!current) return
    const apis = current.search.apis.map((api, i) => (i === index ? { ...api, ...patch } : api))
    applyDraft({ ...current, search: { ...current.search, apis } })
    scheduleSave(delay)
  }

  const removeApi = (index: number) => {
    const current = draftRef.current
    if (!current) return
    applyDraft({
      ...current,
      search: {
        ...current.search,
        apis: current.search.apis.filter((_, i) => i !== index),
      },
    })
    scheduleSave(0)
  }

  const moveApi = (index: number, delta: -1 | 1) => {
    const current = draftRef.current
    if (!current) return
    const next = index + delta
    if (next < 0 || next >= current.search.apis.length) return
    const apis = [...current.search.apis]
    const [item] = apis.splice(index, 1)
    if (!item) return
    apis.splice(next, 0, item)
    applyDraft({ ...current, search: { ...current.search, apis } })
    scheduleSave(0)
  }

  const handleApiFieldBlur = (index: number) => {
    const current = draftRef.current
    const api = current?.search.apis[index]
    if (!api) return
    const errors = searchApiValidation(api)
    const error = errors.baseUrl ?? errors.newKeys
    if (error) {
      showToast('error', `搜索 API 保存失败：${error}`)
      return
    }
    flushSave()
  }

  const providerOptions = useMemo(() => {
    const map = new Map<string, string>()
    for (const option of models) {
      if (!option.capabilities.includes('web_search')) continue
      if (!map.has(option.providerId)) map.set(option.providerId, option.providerName)
    }
    return [...map.entries()]
  }, [models])

  const apiValidations = useMemo(
    () => (draft ? draft.search.apis.map((api) => searchApiValidation(api)) : []),
    [draft],
  )

  const selectedSearchProvider =
    draft && typeof draft.search.provider === 'object' ? draft.search.provider.provider : null

  const mcpBase = `${gatewayUrl.replace(/\/+$/, '')}/mcp/agentx`

  return (
    <Section
      id="capabilities"
      title="模型能力"
      hint="识图、生图、视频生成、语音与联网搜索的默认模型和本地 MCP 服务地址"
    >
      {loading ? (
        <div className={viewStyles.row}>
          <div className={viewStyles.label}>
            读取模型能力配置
            <small>正在读取本地网关的模型能力设置</small>
          </div>
        </div>
      ) : loadError ? (
        <div className={viewStyles.row}>
          <div className={viewStyles.label}>
            读取模型能力失败：{loadError}
            <small>请确认本地网关服务正在运行</small>
          </div>
          <div className={viewStyles.control}>
            <Button type="button" size="sm" variant="secondary" onClick={() => void load()}>
              重试
            </Button>
          </div>
        </div>
      ) : draft ? (
        <>
          <CapabilityModelRow
            label="识图模型"
            hint="文本模型收到图片时，先由识图模型描述图片；也可通过识图 MCP 工具主动调用"
            capability="vision"
            capabilityLabel="识图"
            value={draft.vision}
            options={models}
            offNote="不自动描述图片，收到图片时直接转发给对话模型"
            onChange={(value) => patchDraft({ vision: value })}
          />
          <CapabilityModelRow
            label="生图模型"
            hint="POST /v1/images/generations 与 generate_image MCP 工具的默认模型"
            capability="image_generation"
            capabilityLabel="生图"
            value={draft.image}
            options={models}
            offNote="不通过 AgentX 生成图片"
            onChange={(value) => patchDraft({ image: value })}
          />
          <CapabilityModelRow
            label="视频生成"
            hint="create_video / generate_video 使用的默认模型，异步任务完成后可查询并下载"
            capability="video_generation"
            capabilityLabel="视频生成"
            value={draft.video}
            options={models}
            offNote="不通过 AgentX 生成视频"
            onChange={(value) => patchDraft({ video: value })}
          />
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              生图分辨率
              <small>Agent 未指定尺寸时使用；自动表示不额外传 size</small>
            </div>
            <div className={viewStyles.control}>
              <SettingsSelect
                label="生图分辨率"
                size="compact"
                value={draft.imageResolution}
                onChange={(value) => patchDraft({ imageResolution: value })}
                groups={[
                  {
                    options: [
                      ...(!RESOLUTION_OPTIONS.includes(draft.imageResolution)
                        ? [{ value: draft.imageResolution, label: draft.imageResolution }]
                        : []),
                      ...RESOLUTION_OPTIONS.map((option) => ({
                        value: option,
                        label: option === 'auto' ? '自动' : option,
                      })),
                    ],
                  },
                ]}
              />
            </div>
          </div>
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              生图超时
              <small>单次生图请求的最长等待时间</small>
            </div>
            <div className={viewStyles.control}>
              <SettingsSelect
                label="生图超时"
                size="compact"
                value={String(draft.imageTimeoutSecs)}
                onChange={(value) => patchDraft({ imageTimeoutSecs: Number(value) })}
                groups={[
                  {
                    options: [
                      ...(!TIMEOUT_OPTIONS.some(
                        (option) => option.value === draft.imageTimeoutSecs,
                      )
                        ? [
                            {
                              value: String(draft.imageTimeoutSecs),
                              label: `${draft.imageTimeoutSecs} 秒`,
                            },
                          ]
                        : []),
                      ...TIMEOUT_OPTIONS.map((option) => ({
                        value: String(option.value),
                        label: option.label,
                      })),
                    ],
                  },
                ]}
              />
            </div>
          </div>

          <CapabilityModelRow
            label="语音转文字"
            hint="POST /v1/audio/transcriptions 的默认模型"
            capability="speech_to_text"
            capabilityLabel="语音转文字"
            value={draft.speechToText}
            options={models}
            offNote="不通过 AgentX 转写语音"
            onChange={(value) => patchDraft({ speechToText: value })}
          />
          <CapabilityModelRow
            label="文字转语音"
            hint="POST /v1/audio/speech 的默认模型"
            capability="text_to_speech"
            capabilityLabel="文字转语音"
            value={draft.textToSpeech}
            options={models}
            offNote="不通过 AgentX 合成语音"
            onChange={(value) => patchDraft({ textToSpeech: value })}
          />

          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              优先顺序
              <small>同时配置代搜供应商与搜索 API 时先用哪一类，失败后自动回退</small>
            </div>
            <div className={viewStyles.control}>
              <Segmented
                value={draft.search.prefer}
                options={[
                  { value: 'providerFirst', label: '优先代搜供应商' },
                  { value: 'apiFirst', label: '优先搜索 API' },
                ]}
                onChange={(value) => patchSearch({ prefer: value })}
                label="联网搜索优先顺序"
              />
            </div>
          </div>
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              代搜供应商
              <small>选择带 web_search 能力模型的自定义供应商，由它替不能搜索的模型执行搜索</small>
            </div>
            <div className={viewStyles.control}>
              <SettingsSelect
                label="代搜供应商"
                value={providerChoiceToSelect(draft.search.provider)}
                onChange={(value) =>
                  patchSearch({ provider: selectToProviderChoice(value) })
                }
                groups={[
                  {
                    options: [
                      { value: 'auto', label: '自动' },
                      { value: 'off', label: '关闭' },
                      ...(selectedSearchProvider &&
                      !providerOptions.some(([id]) => id === selectedSearchProvider)
                        ? [
                            {
                              value: `provider:${selectedSearchProvider}`,
                              label: `已失效 · ${selectedSearchProvider}`,
                            },
                          ]
                        : []),
                      ...providerOptions.map(([id, name]) => ({
                        value: `provider:${id}`,
                        label: `${name}（${id}）`,
                      })),
                    ],
                  },
                ]}
              />
            </div>
          </div>
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              搜索 API
              <small>按列表顺序回退；一个 API 可填多个 Key（逗号分隔），失败时尝试下一个 Key</small>
            </div>
            <div className={viewStyles.control}>
              <Button type="button" size="sm" variant="secondary" onClick={addApi}>
                <Plus size={13} strokeWidth={1.9} aria-hidden="true" />
                添加搜索 API
              </Button>
            </div>
          </div>
          {draft.search.apis.length === 0 ? (
            <div className={viewStyles.row}>
              <div className={viewStyles.label}>
                尚未配置搜索 API
                <small>可添加 Tavily、Brave、Exa 或 SearXNG；不配置时仅使用模型自带搜索</small>
              </div>
            </div>
          ) : (
            draft.search.apis.map((api, index) => {
              const meta = API_KINDS.find((item) => item.value === api.kind) ?? API_KINDS[0]!
              const validation = apiValidations[index]
              return (
                <div key={`${api.id}-${index}`} className={styles.apiBlock}>
                  <div className={styles.apiHead}>
                    <div className={viewStyles.label}>
                      搜索 API {index + 1}
                      <small>
                        {meta.label} · {api.enabled ? '已启用' : '已停用'}
                      </small>
                    </div>
                    <div className={viewStyles.control}>
                      <Button
                        type="button"
                        size="sm" variant="secondary" iconOnly
                        aria-label="上移搜索 API"
                        disabled={index === 0}
                        onClick={() => moveApi(index, -1)}
                      >
                        <ArrowUp size={13} strokeWidth={1.8} aria-hidden="true" />
                      </Button>
                      <Button
                        type="button"
                        size="sm" variant="secondary" iconOnly
                        aria-label="下移搜索 API"
                        disabled={index === draft.search.apis.length - 1}
                        onClick={() => moveApi(index, 1)}
                      >
                        <ArrowDown size={13} strokeWidth={1.8} aria-hidden="true" />
                      </Button>
                      <Switch
                        checked={api.enabled}
                        onChange={() => updateApi(index, { enabled: !api.enabled })}
                        label={`启用 ${api.name || meta.label}`}
                      />
                      <Button
                        type="button"
                        size="sm" variant="danger-soft" iconOnly
                        aria-label="删除搜索 API"
                        onClick={() => removeApi(index)}
                      >
                        <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                      </Button>
                    </div>
                  </div>
                  <div className={styles.apiFields}>
                    <div className={styles.field}>
                      <span className={styles.fieldLabel}>类型</span>
                      <SettingsSelect
                        label="搜索 API 类型"
                        size="full"
                        value={api.kind}
                        onChange={(value) => {
                          const kind = value as SearchApiKind
                          const info = API_KINDS.find((item) => item.value === kind)
                          updateApi(index, {
                            kind,
                            name:
                              !api.name || API_KINDS.some((item) => item.defaultName === api.name)
                                ? (info?.defaultName ?? api.name)
                                : api.name,
                          })
                        }}
                        groups={[
                          {
                            options: API_KINDS.map((item) => ({
                              value: item.value,
                              label: item.label,
                            })),
                          },
                        ]}
                      />
                    </div>
                    <label className={styles.field}>
                      <span className={styles.fieldLabel}>名称</span>
                      <Input
                        size="sm"
                        value={api.name}
                        aria-label="搜索 API 名称"
                        placeholder={meta.defaultName}
                        onChange={(event) => updateApi(index, { name: event.target.value }, 600)}
                        onBlur={() => handleApiFieldBlur(index)}
                        onKeyDown={(event) => {
                          if (event.key === 'Enter') event.currentTarget.blur()
                        }}
                      />
                    </label>
                    <label className={`${styles.field} ${styles.fieldFull}`}>
                      <span className={styles.fieldLabel}>API 地址</span>
                      <Input
                        size="sm" mono
                        value={api.baseUrl}
                        invalid={Boolean(validation?.baseUrl)}
                        aria-label="搜索 API 地址"
                        placeholder={meta.placeholder}
                        spellCheck={false}
                        onChange={(event) => updateApi(index, { baseUrl: event.target.value }, 600)}
                        onBlur={() => handleApiFieldBlur(index)}
                        onKeyDown={(event) => {
                          if (event.key === 'Enter') event.currentTarget.blur()
                        }}
                      />
                      {validation?.baseUrl ? (
                        <small className={styles.fieldError}>{validation.baseUrl}</small>
                      ) : null}
                    </label>
                    <div className={`${styles.field} ${styles.fieldFull}`}>
                      <span className={styles.fieldLabel}>API Key</span>
                      <Input
                        size="sm" mono
                        type="password"
                        value={api.newKeys}
                        invalid={Boolean(validation?.newKeys)}
                        aria-label={`${meta.label} API Key`}
                        placeholder={
                          api.clearApiKeys || api.apiKeyCount === 0
                            ? 'API Key，多个用逗号分隔'
                            : '输入新 API Key 以替换已保存密钥，留空保持不变'
                        }
                        autoComplete="off"
                        spellCheck={false}
                        onChange={(event) => updateApi(index, { newKeys: event.target.value }, 600)}
                        onBlur={() => handleApiFieldBlur(index)}
                        onKeyDown={(event) => {
                          if (event.key === 'Enter') event.currentTarget.blur()
                        }}
                      />
                      {validation?.newKeys ? (
                        <small className={styles.fieldError}>{validation.newKeys}</small>
                      ) : null}
                      <div className={styles.keyRow}>
                        {api.apiKeyCount > 0 && !api.clearApiKeys ? (
                          <span>已保存 {api.apiKeyCount} 个 Key：{api.apiKeyPreviews.join('、')}</span>
                        ) : (
                          <span>尚未保存 API Key</span>
                        )}
                        {api.apiKeyCount > 0 && !api.clearApiKeys ? (
                          <Button
                            type="button"
                            variant="link" size="sm"
                            onClick={() => updateApi(index, { clearApiKeys: true, newKeys: '' })}
                          >
                            清除已保存密钥
                          </Button>
                        ) : null}
                        {api.clearApiKeys ? (
                          <Button
                            type="button"
                            variant="link" size="sm"
                            onClick={() => updateApi(index, { clearApiKeys: false })}
                          >
                            撤销清除
                          </Button>
                        ) : null}
                      </div>
                    </div>
                  </div>
                </div>
              )
            })
          )}
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              自带联网搜索的模型
              <small>控制联网搜索接口与 MCP 是否调用供应商模型自带搜索；仅用搜索 API 时不调用供应商原生搜索</small>
            </div>
            <div className={viewStyles.control}>
              <Segmented
                value={draft.search.nativeModels}
                options={[
                  { value: 'native', label: '模型自带搜索' },
                  { value: 'proxy', label: '仅用搜索 API' },
                ]}
                onChange={(value) => patchSearch({ nativeModels: value })}
                label="自带联网搜索的模型"
              />
            </div>
          </div>
          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              每次搜索结果条数
              <small>客户端未指定条数时使用，范围 1–20</small>
            </div>
            <div className={viewStyles.control}>
              <SettingsSelect
                label="每次搜索结果条数"
                size="compact"
                value={String(draft.search.resultCount)}
                onChange={(value) => patchSearch({ resultCount: Number(value) })}
                groups={[
                  {
                    options: [
                      ...(!RESULT_COUNT_OPTIONS.includes(draft.search.resultCount)
                        ? [
                            {
                              value: String(draft.search.resultCount),
                              label: String(draft.search.resultCount),
                            },
                          ]
                        : []),
                      ...RESULT_COUNT_OPTIONS.map((option) => ({
                        value: String(option),
                        label: String(option),
                      })),
                    ],
                  },
                ]}
              />
            </div>
          </div>

          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              MCP 服务器
              <small>
                连接 Agent 时自动写入识图、生图/视频与联网搜索工具，无需手动配置
                {mcpAgents.length > 0
                  ? `；已安装到：${mcpAgents.join('、')}`
                  : '；当前暂无已安装的 Agent'}
              </small>
            </div>
          </div>
          {[
            { label: '识图 MCP', url: `${mcpBase}/vision` },
            { label: '生图 / 视频 MCP', url: `${mcpBase}/image` },
            { label: '联网搜索 MCP', url: `${mcpBase}/web-search` },
          ].map((item) => (
            <div key={item.url} className={viewStyles.row}>
              <div className={viewStyles.label}>
                {item.label}
                <small className={styles.mcpUrl}>{item.url}</small>
              </div>
              <div className={viewStyles.control}>
                <CopyButton value={item.url} label="复制地址" />
              </div>
            </div>
          ))}
        </>
      ) : null}
    </Section>
  )
}
