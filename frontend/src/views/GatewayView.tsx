import { useEffect, useMemo, useState, type FormEvent } from 'react'
import {
  Boxes,
  Check,
  ChevronDown,
  Eye,
  EyeOff,
  RefreshCw,
  Search,
  TriangleAlert,
  X,
} from 'lucide-react'
import {
  fetchPluginProviders,
  updateSettings,
  type PluginProviderInfo,
  type PublicProvider,
  type SettingsPayload,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { useToast } from '@/components/Toast'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import type { Protocol } from '@/types'
import { gatewayRootUrl } from '@/utils/address'
import styles from './GatewayView.module.css'

type SnippetLang = 'curl' | 'python' | 'node'

const OPENAI_FLAVOR: { id: Protocol; label: string; note: string; base: 'v1' | 'root' } = {
  id: 'openai',
  label: 'OpenAI Chat',
  note: 'Chat Completions，适用于大多数兼容 OpenAI 的客户端与 SDK。',
  base: 'v1',
}

const FLAVORS: Array<{ id: Protocol; label: string; note: string; base: 'v1' | 'root' }> = [
  OPENAI_FLAVOR,
  {
    id: 'responses',
    label: 'Responses',
    note: 'OpenAI Responses API，Codex 等较新的客户端使用。',
    base: 'v1',
  },
  {
    id: 'anthropic',
    label: 'Anthropic',
    note: 'Messages API，Claude Code 与 Anthropic SDK 使用。',
    base: 'root',
  },
  {
    id: 'gemini',
    label: 'Gemini',
    note: 'generateContent API，Gemini CLI 与 google-genai SDK 使用。',
    base: 'root',
  },
]

const LANGS: Array<{ id: SnippetLang; label: string }> = [
  { id: 'curl', label: 'curl' },
  { id: 'python', label: 'Python' },
  { id: 'node', label: 'Node' },
]

interface ModelEntry {
  id: string
  providerId: string
  providerName: string
  protocol: Protocol
  alias: boolean
}

function buildSnippet(
  flavor: Protocol,
  lang: SnippetLang,
  ctx: { rootUrl: string; endpoint: string; model: string; key: string },
): string {
  const { rootUrl, endpoint, key } = ctx
  const model = ctx.model || 'provider/model'
  const modelJson = JSON.stringify(model)
  const keyJson = JSON.stringify(key)

  if (lang === 'curl') {
    if (flavor === 'openai') {
      return `curl ${endpoint}/chat/completions \\\n  -H "Content-Type: application/json" \\\n  -H "Authorization: Bearer ${key}" \\\n  -d '{\n    "model": ${modelJson},\n    "messages": [{"role": "user", "content": "你好"}]\n  }'`
    }
    if (flavor === 'responses') {
      return `curl ${endpoint}/responses \\\n  -H "Content-Type: application/json" \\\n  -H "Authorization: Bearer ${key}" \\\n  -d '{\n    "model": ${modelJson},\n    "input": "你好"\n  }'`
    }
    if (flavor === 'anthropic') {
      return `curl ${rootUrl}/v1/messages \\\n  -H "Content-Type: application/json" \\\n  -H "x-api-key: ${key}" \\\n  -H "anthropic-version: 2023-06-01" \\\n  -d '{\n    "model": ${modelJson},\n    "max_tokens": 1024,\n    "messages": [{"role": "user", "content": "你好"}]\n  }'`
    }
    return `curl ${rootUrl}/v1beta/models/${model}:generateContent \\\n  -H "Content-Type: application/json" \\\n  -H "x-goog-api-key: ${key}" \\\n  -d '{\n    "contents": [{"parts": [{"text": "你好"}]}]\n  }'`
  }

  if (lang === 'python') {
    if (flavor === 'openai') {
      return `from openai import OpenAI

client = OpenAI(base_url=${JSON.stringify(endpoint)}, api_key=${keyJson})
r = client.chat.completions.create(
    model=${modelJson},
    messages=[{"role": "user", "content": "你好"}],
)
print(r.choices[0].message.content)`
    }
    if (flavor === 'responses') {
      return `from openai import OpenAI

client = OpenAI(base_url=${JSON.stringify(endpoint)}, api_key=${keyJson})
r = client.responses.create(model=${modelJson}, input="你好")
print(r.output_text)`
    }
    if (flavor === 'anthropic') {
      return `import anthropic

client = anthropic.Anthropic(base_url=${JSON.stringify(rootUrl)}, api_key=${keyJson})
m = client.messages.create(
    model=${modelJson},
    max_tokens=1024,
    messages=[{"role": "user", "content": "你好"}],
)
print(m.content[0].text)`
    }
    return `from google import genai

client = genai.Client(
    api_key=${keyJson},
    http_options={"base_url": ${JSON.stringify(rootUrl)}},
)
r = client.models.generate_content(model=${modelJson}, contents="你好")
print(r.text)`
  }

  if (flavor === 'openai') {
    return `import OpenAI from "openai";

const client = new OpenAI({ baseURL: ${JSON.stringify(endpoint)}, apiKey: ${keyJson} });
const r = await client.chat.completions.create({
  model: ${modelJson},
  messages: [{ role: "user", content: "你好" }],
});
console.log(r.choices[0].message.content);`
  }
  if (flavor === 'responses') {
    return `import OpenAI from "openai";

const client = new OpenAI({ baseURL: ${JSON.stringify(endpoint)}, apiKey: ${keyJson} });
const r = await client.responses.create({ model: ${modelJson}, input: "你好" });
console.log(r.output_text);`
  }
  if (flavor === 'anthropic') {
    return `import Anthropic from "@anthropic-ai/sdk";

const client = new Anthropic({ baseURL: ${JSON.stringify(rootUrl)}, apiKey: ${keyJson} });
const m = await client.messages.create({
  model: ${modelJson},
  max_tokens: 1024,
  messages: [{ role: "user", content: "你好" }],
});
console.log(m.content[0].text);`
  }
  return `import { GoogleGenAI } from "@google/genai";

const ai = new GoogleGenAI({
  apiKey: ${keyJson},
  httpOptions: { baseUrl: ${JSON.stringify(rootUrl)} },
});
const r = await ai.models.generateContent({ model: ${modelJson}, contents: "你好" });
console.log(r.text);`
}

function isLoopbackBind(value: string): boolean {
  if (value === '::1') return true
  const parts = value.split('.')
  if (parts.length !== 4 || parts[0] !== '127') return false
  return parts.every((part) => {
    if (!/^\d{1,3}$/.test(part)) return false
    const octet = Number(part)
    return octet >= 0 && octet <= 255
  })
}

function maskSecret(value: string): string {
  const prefix = value.startsWith('agentx-') ? 'agentx-' : value.startsWith('antx-') ? 'antx-' : ''
  const rest = prefix ? value.slice(prefix.length) : value
  if (rest.length <= 6) return `${prefix}••••••`
  const tail = rest.slice(-4)
  return `${prefix}${'•'.repeat(Math.max(6, Math.min(20, rest.length - 4)))}${tail}`
}

function generateGatewayApiKey(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
  return `agentx-${hex}`
}

interface GatewayViewProps {
  settings: SettingsPayload | null
  providers: PublicProvider[]
  onChanged: () => Promise<void> | void
  onGoProviders: () => void
}

export function GatewayView({
  settings,
  providers,
  onChanged,
  onGoProviders,
}: GatewayViewProps) {
  const [flavor, setFlavor] = useState<Protocol>('openai')
  const [lang, setLang] = useState<SnippetLang>('curl')
  const [selectedModel, setSelectedModel] = useState('')
  const [query, setQuery] = useState('')
  const [showApiKey, setShowApiKey] = useState(false)
  const [expandedModelGroups, setExpandedModelGroups] = useState<Set<string>>(new Set())
  const [pluginProviders, setPluginProviders] = useState<PluginProviderInfo[]>([])

  useEffect(() => {
    let cancelled = false
    const load = async () => {
      try {
        const catalog = await fetchPluginProviders()
        if (!cancelled && catalog.state === 'ready') {
          setPluginProviders(catalog.providers)
        }
      } catch {
        // 插件目录不可用时只展示普通供应商模型。
      }
    }
    void load()
    const timer = window.setInterval(() => {
      if (!document.hidden) void load()
    }, 15_000)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [])

  const [bindDraft, setBindDraft] = useState(settings?.bind ?? '127.0.0.1')
  const [portDraft, setPortDraft] = useState(String(settings?.port ?? 3426))
  const [timeoutDraft, setTimeoutDraft] = useState(String(settings?.requestTimeoutSecs ?? 120))
  const [apiKeyDraft, setApiKeyDraft] = useState(settings?.apiKey ?? '')
  const [saving, setSaving] = useState(false)
  const { showToast } = useToast()

  const runtimeBind = settings?.runtimeBind ?? settings?.bind ?? '127.0.0.1'
  const runtimePort = settings?.runtimePort ?? settings?.port ?? 3426
  const runtimeRoot = gatewayRootUrl(runtimeBind, runtimePort)
  const runtimeAddress = runtimeRoot.replace(/^http:\/\//, '')
  const endpoint = `${runtimeRoot}/v1`
  const restartPending = settings?.restartRequired ?? false
  const apiKey = settings?.apiKey ?? ''

  const activeFlavor = FLAVORS.find((item) => item.id === flavor) ?? OPENAI_FLAVOR
  const apiBase = activeFlavor.base === 'v1' ? endpoint : runtimeRoot

  const models = useMemo<ModelEntry[]>(() => {
    const seen = new Set<string>()
    const out: ModelEntry[] = []
    for (const provider of providers) {
      if (!provider.enabled) continue
      const aliases = Object.keys(provider.modelMap ?? {})
      const candidates: Array<{ id: string; alias: boolean }> = [
        ...(provider.modelNames ?? []).map((id) => ({ id, alias: false })),
        ...aliases.map((id) => ({ id, alias: true })),
      ]
      for (const candidate of candidates) {
        const id = candidate.id.trim()
        if (!id || seen.has(id)) continue
        seen.add(id)
        out.push({
          id,
          providerId: provider.id,
          providerName: provider.name,
          protocol: provider.protocol,
          alias: candidate.alias,
        })
      }
    }
    const pluginProtocols: Record<string, Protocol> = {
      anthropic: 'anthropic',
      responses: 'responses',
      chat: 'openai',
    }
    for (const provider of pluginProviders) {
      if (!provider.signedIn || provider.accounts.length === 0) continue
      for (const model of provider.models) {
        const protocol = pluginProtocols[model.protocol]
        if (!protocol) continue
        const id = `${provider.id}/${model.id}`
        if (seen.has(id)) continue
        seen.add(id)
        out.push({
          id,
          providerId: `plugin-${provider.id}-${model.protocol}`,
          providerName: provider.name,
          protocol,
          alias: false,
        })
      }
    }
    return out
  }, [pluginProviders, providers])

  useEffect(() => {
    if (!models.some((item) => item.id === selectedModel)) {
      setSelectedModel(models[0]?.id ?? '')
    }
  }, [models, selectedModel])

  const filteredModels = useMemo(() => {
    const keyword = query.trim().toLowerCase()
    if (!keyword) return models
    return models.filter((item) =>
      `${item.id} ${item.providerName} ${PROTOCOL_LABELS[item.protocol]}`
        .toLowerCase()
        .includes(keyword),
    )
  }, [models, query])

  const modelGroups = useMemo(() => {
    const groups: Array<{
      key: string
      providerName: string
      protocol: Protocol
      models: ModelEntry[]
    }> = []
    const index = new Map<string, (typeof groups)[number]>()
    for (const item of filteredModels) {
      let group = index.get(item.providerId)
      if (!group) {
        group = {
          key: item.providerId,
          providerName: item.providerName,
          protocol: item.protocol,
          models: [],
        }
        index.set(item.providerId, group)
        groups.push(group)
      }
      group.models.push(item)
    }
    return groups
  }, [filteredModels])

  useEffect(() => {
    const active = models.find((item) => item.id === selectedModel)
    if (!active) return
    setExpandedModelGroups((prev) => {
      if (prev.has(active.providerId)) return prev
      const next = new Set(prev)
      next.add(active.providerId)
      return next
    })
  }, [models, selectedModel])

  const searchingModels = query.trim() !== ''
  const allGroupsExpanded =
    modelGroups.length > 0 && modelGroups.every((group) => expandedModelGroups.has(group.key))
  const toggleModelGroup = (key: string) => {
    if (searchingModels) return
    setExpandedModelGroups((prev) => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }
  const toggleAllModelGroups = () => {
    if (searchingModels) return
    setExpandedModelGroups(
      allGroupsExpanded ? new Set() : new Set(modelGroups.map((group) => group.key)),
    )
  }

  const snippet = useMemo(
    () =>
      buildSnippet(flavor, lang, {
        rootUrl: runtimeRoot,
        endpoint,
        model: selectedModel,
        key: apiKey || 'YOUR_API_KEY',
      }),
    [flavor, lang, runtimeRoot, endpoint, selectedModel, apiKey],
  )
  // 示例代码默认按密钥显示开关脱敏，避免明文密钥直接出现在首屏；「复制示例」仍复制可直接运行的完整示例。
  const displaySnippet = useMemo(() => {
    if (!apiKey || showApiKey) return snippet
    return snippet.split(apiKey).join(maskSecret(apiKey))
  }, [snippet, apiKey, showApiKey])

  const syncBind = settings?.bind
  const syncPort = settings?.port
  const syncTimeout = settings?.requestTimeoutSecs
  useEffect(() => {
    if (syncBind === undefined) return
    setBindDraft(syncBind)
    setPortDraft(String(syncPort ?? 3426))
    setTimeoutDraft(String(syncTimeout ?? 120))
  }, [syncBind, syncPort, syncTimeout])

  const syncApiKey = settings?.apiKey
  useEffect(() => {
    if (syncApiKey === undefined) return
    setApiKeyDraft(syncApiKey)
  }, [syncApiKey])

  const apiKeyDirty = settings ? apiKeyDraft.trim() !== settings.apiKey : false
  const dirty = settings
    ? bindDraft.trim() !== settings.bind ||
      portDraft.trim() !== String(settings.port) ||
      timeoutDraft.trim() !== String(settings.requestTimeoutSecs) ||
      apiKeyDirty
    : false

  const handleSave = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()

    const bind = bindDraft.trim()
    if (!isLoopbackBind(bind)) {
      showToast('error', '监听地址仅支持 127.0.0.1 或 ::1')
      return
    }
    const portText = portDraft.trim()
    const port = Number(portText)
    if (!/^\d+$/.test(portText) || !Number.isInteger(port) || port < 1024 || port > 65535) {
      showToast('error', '端口需为 1024–65535 的整数')
      return
    }
    const timeoutText = timeoutDraft.trim()
    const timeout = Number(timeoutText)
    if (
      !/^\d+$/.test(timeoutText) ||
      !Number.isInteger(timeout) ||
      timeout < 5 ||
      timeout > 3600
    ) {
      showToast('error', '超时需为 5–3600 秒的整数')
      return
    }
    const nextApiKey = apiKeyDraft.trim()
    const keyChanged = settings ? nextApiKey !== settings.apiKey : false
    if (keyChanged && !/^[A-Za-z0-9._-]{8,128}$/.test(nextApiKey)) {
      showToast('error', 'API Key 需为 8–128 位字母、数字或 . _ -')
      return
    }

    setSaving(true)
    try {
      const updated = await updateSettings({
        bind,
        port,
        requestTimeoutSecs: timeout,
        ...(keyChanged ? { apiKey: nextApiKey } : {}),
      })
      await onChanged()
      let message = keyChanged ? '配置已保存，API Key 已生效' : '网关配置已保存'
      if (updated.restartRequired) {
        message = keyChanged
          ? '配置已保存，API Key 已生效；监听配置重启后生效'
          : '配置已保存；监听配置重启后生效'
      }
      showToast('success', message)
    } catch (err) {
      showToast('error', err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const resetDraft = () => {
    if (!settings) return
    setBindDraft(settings.bind)
    setPortDraft(String(settings.port))
    setTimeoutDraft(String(settings.requestTimeoutSecs))
    setApiKeyDraft(settings.apiKey)
  }

  const handleRegenerateKey = () => {
    if (!settings) return
    setApiKeyDraft(generateGatewayApiKey())
  }

  return (
    <div className={`anim ${styles.page}`}>
      {restartPending ? (
        <div className={styles.pendingBar} role="status">
          <TriangleAlert size={15} strokeWidth={1.8} aria-hidden="true" />
          <span>
            监听地址或端口已保存，重启 AgentX 后生效；当前运行于 <code>http://{runtimeAddress}</code>
          </span>
        </div>
      ) : null}

      <section className={styles.card} aria-labelledby="gateway-connect-title">
        <div className={styles.cardHead}>
          <div>
            <h2 id="gateway-connect-title" className={styles.cardTitle}>
              连接客户端
            </h2>
            <p className={styles.cardSub}>选择客户端使用的协议，复制 Base URL 与示例代码。</p>
          </div>
        </div>

        <div className={styles.cardBody}>
          <div className={styles.field}>
            <span className={styles.fieldLabel}>协议</span>
            <div className={styles.segmented} role="tablist" aria-label="客户端协议">
              {FLAVORS.map((item) => {
                const active = item.id === flavor
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    className={active ? `${styles.segBtn} ${styles.segActive}` : styles.segBtn}
                    onClick={() => setFlavor(item.id)}
                  >
                    {item.label}
                  </button>
                )
              })}
            </div>
            <p className={styles.fieldHint}>{activeFlavor.note}</p>
          </div>

          <div className={styles.connectGrid}>
            <div className={styles.valueField}>
              <span className={styles.fieldLabel}>Base URL</span>
              <div className={styles.valueRow}>
                <code>{apiBase}</code>
                <CopyButton value={apiBase} label="复制" />
              </div>
              <p className={styles.fieldHint}>
                {activeFlavor.base === 'v1'
                  ? 'SDK 的 base URL 直接填写该地址。'
                  : 'SDK 的 base URL 填写该地址，网关会按对应协议拼接路径。'}
              </p>
            </div>

            <div className={styles.valueField}>
              <span className={styles.fieldLabel}>API Key</span>
              <div className={styles.valueRow}>
                <code title={showApiKey ? undefined : '点击右侧按钮显示完整密钥'}>
                  {apiKey ? (showApiKey ? apiKey : maskSecret(apiKey)) : '正在读取…'}
                </code>
                {apiKey ? (
                  <button
                    type="button"
                    className={styles.iconBtn}
                    aria-label={showApiKey ? '隐藏密钥' : '显示密钥'}
                    title={showApiKey ? '隐藏密钥' : '显示密钥'}
                    onClick={() => setShowApiKey((value) => !value)}
                  >
                    {showApiKey ? (
                      <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                    ) : (
                      <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                    )}
                  </button>
                ) : null}
                {apiKey ? <CopyButton value={apiKey} label="复制" /> : null}
              </div>
              <p className={styles.fieldHint}>
                客户端请求需携带该密钥；可在下方「网关配置」中重新生成，保存后生效
              </p>
            </div>
          </div>

          <div className={styles.field}>
            <span className={styles.fieldLabel}>示例模型</span>
            <div className={styles.modelPick}>
              {selectedModel ? (
                <code>{selectedModel}</code>
              ) : (
                <span className={styles.muted}>尚未配置可用模型，示例中使用占位 ID</span>
              )}
              <CopyButton value={selectedModel || 'provider/model'} label="复制模型 ID" />
            </div>
            <p className={styles.fieldHint}>在下方「可用模型」中点击任意模型即可切换示例代码。</p>
          </div>

          <div className={styles.snippet}>
            <div className={styles.snippetHead}>
              <div className={styles.langTabs} role="tablist" aria-label="示例语言">
                {LANGS.map((item) => {
                  const active = item.id === lang
                  return (
                    <button
                      key={item.id}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      className={
                        active ? `${styles.langBtn} ${styles.langActive}` : styles.langBtn
                      }
                      onClick={() => setLang(item.id)}
                    >
                      {item.label}
                    </button>
                  )
                })}
              </div>
              <CopyButton value={snippet} label="复制示例" />
            </div>
            <pre className={styles.snippetPre}>
              <code>{displaySnippet}</code>
            </pre>
          </div>
        </div>
      </section>

      <section className={styles.card} aria-labelledby="gateway-models-title">
        <div className={styles.cardHead}>
          <div>
            <h2 id="gateway-models-title" className={styles.cardTitle}>
              可用模型
              <span className={styles.countBadge}>{models.length}</span>
            </h2>
            <p className={styles.cardSub}>来自已启用供应商的模型与映射别名，点击即可设为上方示例模型。</p>
          </div>
          <div className={styles.headActions}>
            <div className={styles.searchWrap}>
              <Search size={14} className={styles.searchIcon} aria-hidden="true" />
              <input
                className={styles.search}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="搜索模型或供应商"
                aria-label="搜索可用模型"
                spellCheck={false}
              />
              {query ? (
                <button
                  type="button"
                  className={styles.clearSearch}
                  onClick={() => setQuery('')}
                  aria-label="清空搜索"
                >
                  <X size={12} strokeWidth={2} aria-hidden="true" />
                </button>
              ) : null}
            </div>
            {models.length > 0 && modelGroups.length > 1 && !searchingModels ? (
              <button type="button" className={styles.secondaryBtn} onClick={toggleAllModelGroups}>
                {allGroupsExpanded ? '收起全部' : '展开全部'}
              </button>
            ) : null}
            {models.length > 0 ? (
              <CopyButton
                value={filteredModels.map((item) => item.id).join('\n')}
                label={query ? '复制筛选结果' : '复制全部 ID'}
              />
            ) : null}
          </div>
        </div>

        {models.length === 0 ? (
          <div className={styles.empty}>
            <span className={styles.emptyIcon} aria-hidden="true">
              <Boxes size={20} strokeWidth={1.7} />
            </span>
            <strong className={styles.emptyTitle}>还没有暴露的模型</strong>
            <p className={styles.emptyText}>
              先添加并启用供应商，配置模型后即可在这里选择并接入客户端。
            </p>
            <button type="button" className={styles.emptyBtn} onClick={onGoProviders}>
              去配置供应商
            </button>
          </div>
        ) : filteredModels.length === 0 ? (
          <div className={styles.noMatch}>
            没有匹配「{query.trim()}」的模型
            <button type="button" className={styles.linkBtn} onClick={() => setQuery('')}>
              清除搜索
            </button>
          </div>
        ) : (
          <div className={styles.modelGroups}>
            {modelGroups.map((group) => {
              const open = searchingModels || expandedModelGroups.has(group.key)
              const selectedInGroup = group.models.some((item) => item.id === selectedModel)
              return (
                <div key={group.key} className={styles.modelGroup}>
                  <button
                    type="button"
                    className={styles.modelGroupHead}
                    aria-expanded={open}
                    disabled={searchingModels}
                    onClick={() => toggleModelGroup(group.key)}
                  >
                    <ChevronDown
                      size={14}
                      strokeWidth={1.9}
                      className={open ? styles.groupChevronOpen : styles.groupChevron}
                      aria-hidden="true"
                    />
                    <span className={styles.modelGroupName}>{group.providerName}</span>
                    <span className={styles.modelGroupMeta}>
                      {PROTOCOL_LABELS[group.protocol]} · {group.models.length} 个模型
                    </span>
                    {selectedInGroup ? (
                      <span className={styles.modelGroupSelected}>
                        <Check size={11} strokeWidth={2.2} aria-hidden="true" />
                        当前示例
                      </span>
                    ) : null}
                  </button>
                  {open ? (
                    <div className={styles.modelChips}>
                      {group.models.map((item) => {
                        const active = item.id === selectedModel
                        return (
                          <button
                            key={`${item.providerId}-${item.id}`}
                            type="button"
                            className={
                              active ? `${styles.modelChip} ${styles.modelChipActive}` : styles.modelChip
                            }
                            aria-pressed={active}
                            title={`${item.providerName} · ${item.id}${item.alias ? ' · 映射别名' : ''}`}
                            onClick={() => setSelectedModel(item.id)}
                          >
                            <span className={styles.modelChipId}>{item.id}</span>
                            {item.alias ? <em className={styles.modelChipAlias}>映射</em> : null}
                            {active ? (
                              <Check size={12} strokeWidth={2.2} aria-hidden="true" />
                            ) : null}
                          </button>
                        )
                      })}
                    </div>
                  ) : null}
                </div>
              )
            })}
          </div>
        )}
      </section>

      <section className={styles.card} aria-labelledby="gateway-settings-title">
        <div className={styles.cardHead}>
          <div>
            <h2 id="gateway-settings-title" className={styles.cardTitle}>
              网关配置
            </h2>
            <p className={styles.cardSub}>配置监听地址、端口、请求超时与 API Key</p>
          </div>
        </div>

        <form className={styles.settingsForm} onSubmit={(event) => void handleSave(event)}>
          <div className={styles.settingsGrid}>
            <label className={styles.formField}>
              <span className={styles.formLabel}>监听地址</span>
              <input
                className={styles.input}
                value={bindDraft}
                onChange={(event) => setBindDraft(event.target.value)}
                aria-label="监听地址"
                spellCheck={false}
                autoComplete="off"
              />
              <small className={styles.formHint}>仅支持本地回环地址（127.0.0.1 或 ::1）</small>
            </label>
            <label className={styles.formField}>
              <span className={styles.formLabel}>监听端口</span>
              <input
                className={styles.input}
                value={portDraft}
                onChange={(event) => setPortDraft(event.target.value)}
                inputMode="numeric"
                aria-label="监听端口"
                spellCheck={false}
                autoComplete="off"
              />
              <small className={styles.formHint}>1024–65535，修改后需重启 AgentX 生效</small>
            </label>
            <label className={styles.formField}>
              <span className={styles.formLabel}>请求超时（秒）</span>
              <input
                className={styles.input}
                value={timeoutDraft}
                onChange={(event) => setTimeoutDraft(event.target.value)}
                inputMode="numeric"
                aria-label="请求超时秒数"
                spellCheck={false}
                autoComplete="off"
              />
              <small className={styles.formHint}>5–3600 秒，下一次请求立即生效</small>
            </label>
          </div>

          <div className={styles.apiKeyBlock} data-dirty={apiKeyDirty}>
            <div className={styles.apiKeyHead}>
              <div>
                <span className={styles.formLabel}>
                  API Key
                  {apiKeyDirty ? <em className={styles.pendingTag}>待保存</em> : null}
                </span>
                <small className={styles.formHint}>
                  {apiKeyDirty
                    ? '新密钥待生效，保存配置后启用；当前密钥仍可使用'
                    : '客户端调用 /v1 与 /v1beta 接口时需携带；重新生成后需保存配置生效'}
                </small>
              </div>
              <div className={styles.apiKeyActions}>
                {apiKeyDraft || apiKey ? (
                  <CopyButton value={apiKeyDraft || apiKey} label="复制密钥" />
                ) : null}
                <button
                  type="button"
                  className={styles.secondaryBtn}
                  onClick={handleRegenerateKey}
                  disabled={!settings}
                >
                  <RefreshCw size={13} strokeWidth={1.8} aria-hidden="true" />
                  重新生成
                </button>
              </div>
            </div>
            <div className={styles.apiKeyValue}>
              <code title={showApiKey ? undefined : '点击右侧按钮显示完整密钥'}>
                {apiKeyDraft || apiKey
                  ? showApiKey
                    ? apiKeyDraft || apiKey
                    : maskSecret(apiKeyDraft || apiKey)
                  : '正在读取…'}
              </code>
              {apiKeyDraft || apiKey ? (
                <button
                  type="button"
                  className={styles.iconBtn}
                  aria-label={showApiKey ? '隐藏密钥' : '显示密钥'}
                  title={showApiKey ? '隐藏密钥' : '显示密钥'}
                  onClick={() => setShowApiKey((value) => !value)}
                >
                  {showApiKey ? (
                    <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                  ) : (
                    <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                  )}
                </button>
              ) : null}
            </div>
          </div>

          {settings?.configPath ? (
            <div className={styles.configPathRow}>
              <span>配置文件</span>
              <code>{settings.configPath}</code>
              <CopyButton value={settings.configPath} label="复制路径" />
            </div>
          ) : null}

          {restartPending ? (
            <div className={styles.pendingInline} role="status">
              <TriangleAlert size={14} strokeWidth={1.8} aria-hidden="true" />
              <span>
                监听地址或端口已保存，重启 AgentX 后生效；当前运行于{' '}
                <code>http://{runtimeAddress}</code>
              </span>
            </div>
          ) : null}

          <div className={styles.formActions}>
            <button
              type="button"
              className={styles.secondaryBtn}
              disabled={!dirty || saving}
              onClick={resetDraft}
            >
              还原
            </button>
            <button type="submit" className={styles.primaryBtn} disabled={!dirty || saving}>
              {saving ? '保存中…' : '保存配置'}
            </button>
          </div>
        </form>
      </section>
    </div>
  )
}
