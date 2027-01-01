import { useCallback, useEffect, useMemo, useState } from 'react'
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import {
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
import { Toggle } from '@/components/Toggle'
import { useToast } from '@/components/Toast'
import { errorText } from '@/utils/errors'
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

function targetToSelect(value: CapabilityTarget): string {
  if (value === 'auto' || value === 'off') return value
  return `model:${value.model}`
}

function selectToTarget(value: string): CapabilityTarget {
  if (value === 'auto' || value === 'off') return value
  return { model: value.slice('model:'.length) }
}

function providerChoiceToSelect(value: SearchProviderChoice): string {
  if (value === 'auto' || value === 'off') return value
  return `provider:${value.provider}`
}

function selectToProviderChoice(value: string): SearchProviderChoice {
  if (value === 'auto' || value === 'off') return value
  return { provider: value.slice('provider:'.length) }
}

function targetValue(value: CapabilityTarget): string {
  return typeof value === 'object' ? value.model : ''
}

function ModelPicker({
  label,
  hint,
  value,
  options,
  onChange,
}: {
  label: string
  hint: string
  value: CapabilityTarget
  options: CapabilityModelOption[]
  onChange: (value: CapabilityTarget) => void
}) {
  const selected = targetValue(value)
  const known = !selected || options.some((option) => option.value === selected)
  const providers = useMemo(() => {
    const map = new Map<string, { name: string; options: CapabilityModelOption[] }>()
    for (const option of options) {
      const entry = map.get(option.providerId) ?? { name: option.providerName, options: [] }
      entry.options.push(option)
      map.set(option.providerId, entry)
    }
    return [...map.entries()]
  }, [options])

  return (
    <div className={viewStyles.row}>
      <div className={viewStyles.label}>
        {label}
        <small>{hint}</small>
      </div>
      <div className={viewStyles.control}>
        <SettingsSelect
          label={label}
          value={targetToSelect(value)}
          onChange={(next) => onChange(selectToTarget(next))}
          groups={[
            {
              options: [
                { value: 'auto', label: '自动' },
                { value: 'off', label: '关闭' },
                ...(!known
                  ? [{ value: `model:${selected}`, label: `已失效 · ${selected}` }]
                  : []),
              ],
            },
            ...providers.map(([, entry]) => ({
              label: entry.name,
              options: entry.options.map((option) => ({
                value: `model:${option.value}`,
                label: `${option.model}${option.value !== option.model ? `（${option.value}）` : ''}`,
              })),
            })),
          ]}
        />
      </div>
    </div>
  )
}

export function SettingsCapabilitiesSection({ gatewayUrl }: Props) {
  const { showToast } = useToast()
  const [draft, setDraft] = useState<Draft | null>(null)
  const [models, setModels] = useState<CapabilityModelOption[]>([])
  const [initial, setInitial] = useState<string>('')
  const [loading, setLoading] = useState(true)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  const applyResponse = useCallback(
    (config: CapabilitiesConfigView, modelOptions: CapabilityModelOption[]) => {
      const next = toDraft(config)
      setDraft(next)
      setModels(modelOptions)
      setInitial(JSON.stringify(next))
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

  const dirty = draft !== null && JSON.stringify(draft) !== initial

  const patchDraft = (patch: Partial<Draft>) => {
    setDraft((current) => (current ? { ...current, ...patch } : current))
  }

  const patchSearch = (patch: Partial<Draft['search']>) => {
    setDraft((current) =>
      current ? { ...current, search: { ...current.search, ...patch } } : current,
    )
  }

  const addApi = () => {
    if (!draft) return
    const kind = API_KINDS[0]!
    const api: SearchApiDraft = {
      id: '',
      kind: kind.value,
      name: kind.defaultName,
      baseUrl: '',
      enabled: true,
      apiKeyPreviews: [],
      apiKeyCount: 0,
      newKeys: '',
      clearApiKeys: false,
    }
    patchSearch({ apis: [...draft.search.apis, api] })
  }

  const updateApi = (index: number, patch: Partial<SearchApiDraft>) => {
    if (!draft) return
    const apis = draft.search.apis.map((api, i) => (i === index ? { ...api, ...patch } : api))
    patchSearch({ apis })
  }

  const removeApi = (index: number) => {
    if (!draft) return
    patchSearch({ apis: draft.search.apis.filter((_, i) => i !== index) })
  }

  const moveApi = (index: number, delta: -1 | 1) => {
    if (!draft) return
    const next = index + delta
    if (next < 0 || next >= draft.search.apis.length) return
    const apis = [...draft.search.apis]
    const [item] = apis.splice(index, 1)
    if (!item) return
    apis.splice(next, 0, item)
    patchSearch({ apis })
  }

  const providerOptions = useMemo(() => {
    const map = new Map<string, string>()
    for (const option of models) {
      if (!map.has(option.providerId)) map.set(option.providerId, option.providerName)
    }
    return [...map.entries()]
  }, [models])

  const selectedSearchProvider =
    draft && typeof draft.search.provider === 'object' ? draft.search.provider.provider : null

  const handleSave = async () => {
    if (!draft) return
    setSaving(true)
    try {
      const apis: SearchApiUpdate[] = draft.search.apis.map((api) => {
        const keys = api.newKeys
          .split(/[\n,]/)
          .map((key) => key.trim())
          .filter(Boolean)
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
      const payload: CapabilitiesUpdateInput = {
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
      const response = await updateCapabilities(payload)
      applyResponse(response.config, response.models)
      showToast('success', '模型能力设置已保存，立即生效')
    } catch (err) {
      showToast('error', `保存模型能力失败：${errorText(err)}`)
    } finally {
      setSaving(false)
    }
  }

  const reset = () => {
    if (initial) setDraft(JSON.parse(initial) as Draft)
  }

  const mcpBase = `${gatewayUrl.replace(/\/+$/, '')}/mcp/agentx`

  return (
    <Section
      id="capabilities"
      title="模型能力"
      hint="识图、生图、视频生成、语音与联网搜索的默认模型和本地 MCP 服务地址"
      badge="需保存"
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
            <button type="button" className={viewStyles.actionBtn} onClick={() => void load()}>
              重试
            </button>
          </div>
        </div>
      ) : draft ? (
        <>
          <ModelPicker
            label="识图模型"
            hint="文本模型收到图片时，先由识图模型描述图片；也可通过识图 MCP 工具主动调用"
            value={draft.vision}
            options={models}
            onChange={(value) => patchDraft({ vision: value })}
          />
          <ModelPicker
            label="生图模型"
            hint="POST /v1/images/generations 与 generate_image MCP 工具的默认模型"
            value={draft.image}
            options={models}
            onChange={(value) => patchDraft({ image: value })}
          />
          <ModelPicker
            label="视频生成"
            hint="create_video / generate_video 使用的默认模型，异步任务完成后可查询并下载"
            value={draft.video}
            options={models}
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

          <ModelPicker
            label="语音转文字"
            hint="POST /v1/audio/transcriptions 的默认模型"
            value={draft.speechToText}
            options={models}
            onChange={(value) => patchDraft({ speechToText: value })}
          />
          <ModelPicker
            label="文字转语音"
            hint="POST /v1/audio/speech 的默认模型"
            value={draft.textToSpeech}
            options={models}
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
              <button type="button" className={viewStyles.actionBtn} onClick={addApi}>
                <Plus size={13} strokeWidth={1.9} aria-hidden="true" />
                添加搜索 API
              </button>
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
                      <button
                        type="button"
                        className={`${viewStyles.actionBtn} ${styles.iconBtn}`}
                        aria-label="上移搜索 API"
                        disabled={index === 0}
                        onClick={() => moveApi(index, -1)}
                      >
                        <ArrowUp size={13} strokeWidth={1.8} aria-hidden="true" />
                      </button>
                      <button
                        type="button"
                        className={`${viewStyles.actionBtn} ${styles.iconBtn}`}
                        aria-label="下移搜索 API"
                        disabled={index === draft.search.apis.length - 1}
                        onClick={() => moveApi(index, 1)}
                      >
                        <ArrowDown size={13} strokeWidth={1.8} aria-hidden="true" />
                      </button>
                      <Toggle
                        checked={api.enabled}
                        onChange={() => updateApi(index, { enabled: !api.enabled })}
                        label={`启用 ${api.name || meta.label}`}
                      />
                      <button
                        type="button"
                        className={`${viewStyles.actionBtn} ${viewStyles.dangerBtn} ${styles.iconBtn}`}
                        aria-label="删除搜索 API"
                        onClick={() => removeApi(index)}
                      >
                        <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                      </button>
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
                      <input
                        className={styles.input}
                        value={api.name}
                        aria-label="搜索 API 名称"
                        placeholder={meta.defaultName}
                        onChange={(event) => updateApi(index, { name: event.target.value })}
                      />
                    </label>
                    <label className={`${styles.field} ${styles.fieldFull}`}>
                      <span className={styles.fieldLabel}>API 地址</span>
                      <input
                        className={`${styles.input} ${styles.mono}`}
                        value={api.baseUrl}
                        aria-label="搜索 API 地址"
                        placeholder={meta.placeholder}
                        spellCheck={false}
                        onChange={(event) => updateApi(index, { baseUrl: event.target.value })}
                      />
                    </label>
                    <div className={`${styles.field} ${styles.fieldFull}`}>
                      <span className={styles.fieldLabel}>API Key</span>
                      <input
                        className={`${styles.input} ${styles.mono}`}
                        type="password"
                        value={api.newKeys}
                        aria-label={`${meta.label} API Key`}
                        placeholder={
                          api.clearApiKeys || api.apiKeyCount === 0
                            ? 'API Key，多个用逗号分隔'
                            : '输入新 API Key 以替换已保存密钥，留空保持不变'
                        }
                        autoComplete="off"
                        spellCheck={false}
                        onChange={(event) => updateApi(index, { newKeys: event.target.value })}
                      />
                      <div className={styles.keyRow}>
                        {api.apiKeyCount > 0 && !api.clearApiKeys ? (
                          <span>已保存 {api.apiKeyCount} 个 Key：{api.apiKeyPreviews.join('、')}</span>
                        ) : (
                          <span>尚未保存 API Key</span>
                        )}
                        {api.apiKeyCount > 0 && !api.clearApiKeys ? (
                          <button
                            type="button"
                            className={styles.linkBtn}
                            onClick={() => updateApi(index, { clearApiKeys: true, newKeys: '' })}
                          >
                            清除已保存密钥
                          </button>
                        ) : null}
                        {api.clearApiKeys ? (
                          <button
                            type="button"
                            className={styles.linkBtn}
                            onClick={() => updateApi(index, { clearApiKeys: false })}
                          >
                            撤销清除
                          </button>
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
              <small>供 Claude Code、Codex、Cursor 等 Agent 作为 Streamable HTTP MCP 接入；请求需携带网关 API Key</small>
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

          <div className={viewStyles.row}>
            <div className={viewStyles.label}>
              保存模型能力
              <small>
                {dirty ? '有未保存的修改，保存后立即生效' : '所有修改已保存，保存后立即生效'}
              </small>
            </div>
            <div className={viewStyles.control}>
              <button
                type="button"
                className={viewStyles.actionBtn}
                disabled={!dirty || saving}
                onClick={reset}
              >
                撤销
              </button>
              <button
                type="button"
                className={viewStyles.actionBtn}
                disabled={!dirty || saving}
                onClick={() => void handleSave()}
              >
                {saving ? '保存中…' : '保存模型能力'}
              </button>
            </div>
          </div>
        </>
      ) : null}
    </Section>
  )
}
