import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import { flushSync } from 'react-dom'
import {
  ArrowRight,
  Bot,
  Check,
  CircleAlert,
  Copy,
  FolderOpen,
  Laptop,
  RefreshCw,
  ShieldCheck,
} from 'lucide-react'
import {
  connectAgent,
  disconnectAgent,
  fetchAgents,
  fetchPluginProviders,
  setAgentModel,
  type AgentInfo,
  type PublicProvider,
} from '@/api/client'
import {
  ClaudeLogo,
  CodexLogo,
  GeminiLogo,
  PiLogo,
  QoderLogo,
  WorkBuddyLogo,
  ZCodeLogo,
} from '@/components/BrandLogos'
import { AgentProfilesCard } from '@/components/AgentProfilesCard'
import { AgentScopesCard } from '@/components/AgentScopesCard'
import { Button, Select, StateView, Switch, useToast } from '@/ui'
import { prefersReducedMotion } from '@/utils/motion'
import { copyText } from '@/utils/clipboard'
import { errorText } from '@/utils/errors'
import styles from './AgentsView.module.css'

interface AgentsViewProps {
  providers: PublicProvider[]
  onGoProviders: () => void
}

type BusyAction = 'connect' | 'disconnect' | 'model'

interface BusyState {
  id: string
  action: BusyAction
}

interface InstallCommand {
  via: string
  command: string
}

const IS_WINDOWS = typeof navigator !== 'undefined' && /Windows/i.test(navigator.userAgent)

function getInstallCommands(id: string): InstallCommand[] {
  if (id === 'claude-code') {
    return IS_WINDOWS
      ? [
          { via: 'PowerShell', command: 'irm https://claude.ai/install.ps1 | iex' },
          { via: 'npm', command: 'npm install -g @anthropic-ai/claude-code' },
        ]
      : [
          { via: 'Shell', command: 'curl -fsSL https://claude.ai/install.sh | bash' },
          { via: 'npm', command: 'npm install -g @anthropic-ai/claude-code' },
        ]
  }
  if (id === 'codex') {
    return IS_WINDOWS
      ? [
          {
            via: 'PowerShell',
            command:
              'powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"',
          },
          { via: 'npm', command: 'npm install -g @openai/codex' },
        ]
      : [
          { via: 'Shell', command: 'curl -fsSL https://chatgpt.com/codex/install.sh | sh' },
          { via: 'npm', command: 'npm install -g @openai/codex' },
        ]
  }
  if (id === 'gemini-cli') {
    return [{ via: 'npm', command: 'npm install -g @google/gemini-cli' }]
  }
  if (id === 'pi') {
    return [{ via: 'npm', command: 'npm install -g @earendil-works/pi-coding-agent' }]
  }
  if (id === 'zcode') {
    return [{ via: '官网', command: 'https://zcode.z.ai' }]
  }
  if (id === 'qoder') {
    return [
      { via: '国际版', command: 'https://qoder.com' },
      { via: '国内版', command: 'https://qoder.cn' },
    ]
  }
  if (id === 'workbuddy') {
    return [
      { via: '国内版', command: 'https://www.workbuddy.cn' },
      { via: '国际版', command: 'https://www.workbuddy.ai' },
    ]
  }
  return []
}

function AgentLogo({ id, size = 22 }: { id: string; size?: number }) {
  if (id === 'claude-code') return <ClaudeLogo size={size} />
  if (id === 'codex') return <CodexLogo size={size} />
  if (id === 'gemini-cli') return <GeminiLogo size={size} />
  if (id === 'pi') return <PiLogo size={size} />
  if (id === 'zcode') return <ZCodeLogo size={size} />
  if (id === 'qoder') return <QoderLogo size={size} />
  if (id === 'workbuddy') return <WorkBuddyLogo size={size} />
  return <Bot size={size} strokeWidth={1.7} aria-hidden="true" />
}

function busyText(action: BusyAction | null): string | null {
  if (action === 'connect') return '正在写入 AgentX 配置…'
  if (action === 'model') return '正在切换模型…'
  if (action === 'disconnect') return '正在恢复原始配置…'
  return null
}

export function AgentsView({ providers, onGoProviders }: AgentsViewProps) {
  const [agents, setAgents] = useState<AgentInfo[] | null>(null)
  const [loading, setLoading] = useState(true)
  const [refreshing, setRefreshing] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [selected, setSelected] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState<BusyState | null>(null)
  const [expandedCards, setExpandedCards] = useState<Record<string, boolean>>({})
  const cardTransitionTokenRef = useRef(0)
  const transitionCardIdRef = useRef<string | null>(null)

  const setTransitionCardName = (id: string | null) => {
    const previous = transitionCardIdRef.current
    if (previous) {
      const previousCard = document.querySelector<HTMLElement>(
        `article[data-agent-id="${previous}"]`,
      )
      previousCard?.style.removeProperty('view-transition-name')
    }
    transitionCardIdRef.current = id
    if (!id) return
    const nextCard = document.querySelector<HTMLElement>(`article[data-agent-id="${id}"]`)
    if (nextCard) nextCard.style.viewTransitionName = `agent-card-${id}`
  }
  const [copiedKey, setCopiedKey] = useState<string | null>(null)
  const { showToast } = useToast()
  const copyTimerRef = useRef<number | null>(null)

  useEffect(
    () => () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current)
    },
    [],
  )

  const loadAgents = useCallback(
    async (manual = false) => {
      if (manual) setRefreshing(true)
      try {
        const list = await fetchAgents()
        setAgents(list)
        setLoadError(null)
        if (manual) {
          const detectedCount = list.filter((agent) => agent.detected).length
          const message =
            detectedCount > 0
              ? `已检测到 ${detectedCount} 个本机 Agent`
              : '未检测到本机 Agent'
          showToast('success', message)
        }
      } catch (err) {
        const message = errorText(err)
        setLoadError(message)
        if (manual) showToast('error', `检测失败：${message}`)
      } finally {
        setLoading(false)
        if (manual) setRefreshing(false)
      }
    },
    [showToast],
  )

  useEffect(() => {
    void loadAgents()
  }, [loadAgents])

  // 供应商接入插件的模型也可绑定给 Agent：从插件供应商目录读取「供应商ID/模型ID」。
  const [pluginModels, setPluginModels] = useState<string[]>([])
  useEffect(() => {
    let cancelled = false
    let timer: number | undefined
    const load = async () => {
      try {
        const catalog = await fetchPluginProviders()
        if (cancelled) return
        if (catalog.state === 'ready') {
          const names: string[] = []
          for (const provider of catalog.providers) {
            if (!provider.signedIn) continue
            for (const model of provider.models) {
              // Only models selected for forwarding are exposed to agents;
              // unselected catalog models are not routable on the gateway.
              if (model.protocol && model.selected !== false) {
                names.push(`${provider.id}/${model.id}`)
              }
            }
          }
          setPluginModels(names)
        } else if (catalog.state === 'starting' || catalog.state === 'unloaded') {
          timer = window.setTimeout(() => {
            void load()
          }, 1500)
        } else {
          setPluginModels([])
        }
      } catch {
        // 插件供应商目录暂不可用时不影响其他模型。
      }
    }
    void load()
    return () => {
      cancelled = true
      if (timer !== undefined) window.clearTimeout(timer)
    }
  }, [])

  const models = useMemo(() => {
    const seen = new Set<string>()
    const list: string[] = []
    for (const provider of providers) {
      if (!provider.enabled) continue
      const candidates = [
        ...(provider.modelNames ?? []),
        ...Object.keys(provider.modelMap ?? {}).sort(),
      ]
      for (const candidate of candidates) {
        const id = candidate.trim()
        if (!id) continue
        // 普通供应商模型同样以「供应商ID/模型ID」暴露，避免跨供应商同名冲突。
        const qualified = `${provider.id}/${id}`
        if (seen.has(qualified)) continue
        seen.add(qualified)
        list.push(qualified)
      }
    }
    for (const candidate of pluginModels) {
      const id = candidate.trim()
      if (!id || seen.has(id)) continue
      seen.add(id)
      list.push(id)
    }
    return list
  }, [pluginModels, providers])

  useEffect(() => {
    if (!agents) return
    setSelected((prev) => {
      const next = { ...prev }
      let changed = false
      for (const agent of agents) {
        if (!agent.detected) continue
        const existing = next[agent.id]
        if (agent.connected) {
          const desired = agent.model?.trim() || models[0] || ''
          if (desired && existing !== desired) {
            next[agent.id] = desired
            changed = true
          }
        } else if (!existing || !models.includes(existing)) {
          const fallback = models[0] ?? ''
          if (existing !== fallback) {
            next[agent.id] = fallback
            changed = true
          }
        }
      }
      return changed ? next : prev
    })
  }, [agents, models])

  const detected = useMemo(() => (agents ?? []).filter((agent) => agent.detected), [agents])
  const undetected = useMemo(() => (agents ?? []).filter((agent) => !agent.detected), [agents])
  const connectedCount = detected.filter((agent) => agent.connected).length

  const updateAgent = (updated: AgentInfo) => {
    setAgents((prev) =>
      prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
    )
  }

  // 旧版接入写入的是不带供应商前缀的模型名；若在限定模型中唯一匹配，自动迁移为「供应商ID/模型ID」。
  const migratedModelRef = useRef<Set<string>>(new Set())
  useEffect(() => {
    if (!agents || models.length === 0) return
    for (const agent of agents) {
      if (!agent.detected || !agent.connected) continue
      const current = agent.model?.trim() ?? ''
      if (!current || models.includes(current)) continue
      const matches = models.filter((item) => {
        const slash = item.indexOf('/')
        return slash >= 0 && item.slice(slash + 1) === current
      })
      if (matches.length !== 1) continue
      const target = matches[0]
      if (!target) continue
      const key = `${agent.id}:${current}:${target}`
      if (migratedModelRef.current.has(key)) continue
      migratedModelRef.current.add(key)
      void setAgentModel(agent.id, target)
        .then(updateAgent)
        .catch(() => undefined)
    }
  }, [agents, models])

  const applyModel = async (agent: AgentInfo, model: string, previous: string) => {
    setBusy({ id: agent.id, action: 'model' })
    try {
      const updated = await setAgentModel(agent.id, model)
      updateAgent(updated)
      showToast('success', `${updated.name} 模型已切换为 ${model}，新会话生效`)
    } catch (err) {
      setSelected((prev) => ({ ...prev, [agent.id]: previous }))
      showToast('error', `切换 ${agent.name} 模型失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleModelChange = (agent: AgentInfo, value: string) => {
    if (busy) return
    const previous = selected[agent.id] ?? agent.model ?? ''
    setSelected((prev) => ({ ...prev, [agent.id]: value }))
    if (!agent.connected || value === agent.model) return
    void applyModel(agent, value, previous)
  }

  const handleConnect = async (agent: AgentInfo) => {
    const model = selected[agent.id]?.trim() ?? ''
    if (!model || models.length === 0) {
      showToast('error', '暂无可接入模型，请先在「供应商」页添加模型或登录供应商接入插件')
      return
    }
    setBusy({ id: agent.id, action: 'connect' })
    try {
      const updated = await connectAgent(agent.id, model)
      updateAgent(updated)
      showToast('success', `${updated.name} 已接入 AgentX（含 MCP 工具），新会话生效`)
    } catch (err) {
      showToast('error', `接入 ${agent.name} 失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleRestore = async (agent: AgentInfo) => {
    setBusy({ id: agent.id, action: 'disconnect' })
    try {
      const updated = await disconnectAgent(agent.id)
      updateAgent(updated)
      showToast('success', `已恢复 ${agent.name} 原始配置`)
    } catch (err) {
      showToast('error', `恢复 ${agent.name} 原始配置失败：${errorText(err)}`)
    } finally {
      setBusy(null)
    }
  }

  const handleToggle = (agent: AgentInfo) => {
    if (busy) return
    if (agent.connected) {
      void handleRestore(agent)
    } else {
      void handleConnect(agent)
    }
  }

  const toggleCard = (id: string) => {
    const open = Boolean(expandedCards[id])
    const apply = () => {
      flushSync(() => {
        setExpandedCards((prev) => ({ ...prev, [id]: !prev[id] }))
      })
    }
    const doc = document as Document & {
      startViewTransition?: (callback: () => void) => { finished: Promise<void> }
    }
    const reducedMotion = prefersReducedMotion()
    if (!open || !doc.startViewTransition || reducedMotion) {
      apply()
      return
    }
    const token = ++cardTransitionTokenRef.current
    setTransitionCardName(id)
    document.documentElement.dataset.agentVt = 'true'
    const transition = doc.startViewTransition(apply)
    const finish = () => {
      if (cardTransitionTokenRef.current === token) {
        delete document.documentElement.dataset.agentVt
        setTransitionCardName(null)
      }
    }
    transition.finished.then(finish, finish)
  }

  const handleCopy = async (
    agentName: string,
    key: string,
    command: string,
    label?: string,
  ) => {
    const ok = await copyText(command)
    if (!ok) {
      showToast('error', '复制失败，请手动复制')
      return
    }
    setCopiedKey(key)
    const copiedLabel = label ?? (command.startsWith('http') ? '官网地址' : '安装命令')
    showToast('success', `已复制 ${agentName} ${copiedLabel}`)
    if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current)
    copyTimerRef.current = window.setTimeout(() => {
      setCopiedKey(null)
      copyTimerRef.current = null
    }, 1600)
  }

  const handleRetry = () => {
    setLoading(true)
    setLoadError(null)
    void loadAgents()
  }

  return (
    <div className={`anim ${styles.page}`}>
      <div className={styles.toolbar}>
        <div className={styles.toolbarLead}>
          <span className={styles.toolbarLabel}>
            <Laptop size={13} strokeWidth={1.9} aria-hidden="true" />
            本机
          </span>
          <span className={styles.summaryText}>
            {agents ? (
              <>
                已检测 <b>{detected.length}</b> 个
                <span className={styles.summarySep} aria-hidden="true" />
                已接入 <b>{connectedCount}</b> 个
              </>
            ) : loading ? (
              '正在检测本机 Agent…'
            ) : (
              '检测失败'
            )}
          </span>
          <span className={styles.safetyNote}>
            <ShieldCheck size={12} strokeWidth={1.8} aria-hidden="true" />
            接入前自动备份原配置
          </span>
        </div>
        <Button
          type="button"
           variant="secondary" size="sm"
          onClick={() => void loadAgents(true)}
          disabled={loading || refreshing}
        >
          <RefreshCw
            size={14}
            strokeWidth={1.9}
            className={refreshing ? styles.spin : undefined}
            aria-hidden="true"
          />
          {refreshing ? '检测中…' : '重新检测'}
        </Button>
      </div>

      <AgentProfilesCard onChanged={() => void loadAgents(false)} />
      <AgentScopesCard
        agents={agents ?? []}
        models={models}
        onChanged={() => void loadAgents(false)}
      />

      {!loading && models.length === 0 ? (
        <section className={styles.noModelBar} aria-label="缺少可用模型">
          <span className={styles.noModelIcon} aria-hidden="true">
            <CircleAlert size={17} strokeWidth={1.8} />
          </span>
          <div className={styles.noModelCopy}>
            <strong>尚无可用模型</strong>
            <p>请先在「供应商」页添加并启用模型，或登录供应商接入插件，再接入 Agent。</p>
          </div>
          <Button type="button"  variant="link" size="sm" onClick={onGoProviders}>
            去配置供应商
            <ArrowRight size={14} strokeWidth={1.9} aria-hidden="true" />
          </Button>
        </section>
      ) : null}

      {loading ? (
        <section className={styles.stateCard}>
          <StateView
            size="md"
            loading
            title="正在检测本机 Agent 配置"
            description="正在扫描本机 Agent 配置文件与可用模型"
          />
        </section>
      ) : loadError && !agents ? (
        <section className={styles.stateCard} role="alert">
          <StateView
            size="md"
            tone="danger"
            icon={<CircleAlert size={22} strokeWidth={1.7} />}
            title="无法读取本机 Agent 配置"
            description={loadError}
            actions={
              <Button type="button" variant="secondary" size="md" onClick={handleRetry}>
                重新检测
              </Button>
            }
          />
        </section>
      ) : (
        <>
          {detected.length === 0 ? (
            <section className={styles.stateCard}>
              <StateView
                size="md"
                tone="accent"
                icon={<Bot size={22} strokeWidth={1.7} />}
                title="没有检测到本机 Agent 配置"
                description="支持 Claude Code、Codex、Gemini CLI、Pi、Qoder、ZCode 与 WorkBuddy。安装并运行一次后，点击「重新检测」。"
              />
            </section>
          ) : (
            <div className={styles.agentGrid}>
              {detected.map((agent) => {
                const connected = agent.connected
                const busyHere = busy?.id === agent.id ? busy.action : null
                const busyLabel = busyText(busyHere)
                const open = Boolean(expandedCards[agent.id])
                const modelValue = selected[agent.id] ?? agent.model ?? ''
                const cardModels =
                  modelValue && !models.includes(modelValue) ? [modelValue, ...models] : models
                const switchDisabled =
                  busy !== null ||
                  Boolean(agent.error) ||
                  (!connected && (!modelValue || cardModels.length === 0))
                const noModels = cardModels.length === 0
                const mcpSummary = agent.mcpInstalled
                  ? '已安装 · 识图 / 生图视频 / 联网搜索'
                  : connected
                    ? '未安装'
                    : '未接入'

                return (
                  <article
                    key={agent.id}
                    className={styles.agentCard}
                    data-agent-id={agent.id}
                    data-connected={connected ? 'true' : undefined}
                    data-expanded={open ? 'true' : 'false'}
                  >
                    <div className={styles.cardHead}>
                      <button
                        type="button"
                        className={styles.identityButton}
                        aria-expanded={open}
                        aria-controls={`agent-body-${agent.id}`}
                        aria-label={`${open ? '收起' : '展开'} ${agent.name} 配置`}
                        title={open ? '收起配置' : '展开配置'}
                        onClick={() => toggleCard(agent.id)}
                      >
                        <span className={styles.logoBox} data-agent={agent.id} aria-hidden="true">
                          <AgentLogo id={agent.id} size={22} />
                        </span>
                        <span className={styles.identityText}>
                          <span className={styles.agentName}>{agent.name}</span>
                          <span
                            className={styles.agentDesc}
                            data-busy={busyLabel ? 'true' : undefined}
                            data-error={agent.error && !busyLabel ? 'true' : undefined}
                            title={agent.error ?? undefined}
                          >
                            {busyLabel ?? agent.error ?? agent.description}
                          </span>
                        </span>
                      </button>
                      {!open ? (
                        <span
                          className={styles.collapsedModel}
                          data-empty={agent.model ? undefined : 'true'}
                          title={`当前模型：${agent.model ?? '官方默认'}`}
                        >
                          {agent.model ?? '官方默认'}
                        </span>
                      ) : null}
                      <div className={styles.headActions}>
                        {busyHere ? (
                          <RefreshCw
                            size={13}
                            strokeWidth={2}
                            className={styles.spin}
                            aria-hidden="true"
                          />
                        ) : null}
                        <Switch
                          checked={connected}
                          disabled={switchDisabled}
                          label={
                            connected
                              ? `关闭 ${agent.name} 接入并恢复原配置`
                              : `将 ${agent.name} 接入 AgentX`
                          }
                          onChange={() => handleToggle(agent)}
                        />
                      </div>
                    </div>

                    <div
                      className={styles.cardCollapse}
                      id={`agent-body-${agent.id}`}
                      data-open={open ? 'true' : 'false'}
                      aria-hidden={!open}
                    >
                      <div className={styles.cardCollapseClip}>
                        <div className={styles.cardBody}>
                          <div className={styles.modelRow}>
                            <div className={styles.modelIntro}>
                              <span className={styles.modelLabel}>AgentX 模型</span>
                              {!noModels ? (
                                <p className={styles.modelHint}>
                                  <ShieldCheck
                                    size={13}
                                    strokeWidth={1.8}
                                    aria-hidden="true"
                                  />
                                  {connected
                                    ? '原始配置已备份，修改将在新会话或重启对应 Agent 后生效'
                                    : '打开右上角开关即可接入 AgentX，接入前会自动备份原始配置'}
                                </p>
                              ) : null}
                            </div>
                            <div className={styles.modelControl}>
                              {noModels ? (
                                <div className={styles.modelEmpty}>
                                  <span className={styles.modelEmptyText}>
                                    <CircleAlert size={13} strokeWidth={1.8} aria-hidden="true" />
                                    暂无可用模型
                                  </span>
                                  <Button
                                    type="button"
                                    variant="link"
                                    size="sm"
                                    onClick={onGoProviders}
                                  >
                                    去配置供应商
                                    <ArrowRight size={13} strokeWidth={1.9} aria-hidden="true" />
                                  </Button>
                                </div>
                              ) : (
                                <Select
                                  value={modelValue}
                                  onChange={(value) => handleModelChange(agent, value)}
                                  label={`${agent.name} 使用的 AgentX 模型`}
                                  placeholder="选择模型"
                                  options={cardModels.map((model) => ({
                                    value: model,
                                    label: model,
                                  }))}
                                  size="md"
                                  width="full"
                                  loading={busyHere === 'model'}
                                  disabled={busy !== null || Boolean(agent.error)}
                                />
                              )}
                            </div>
                          </div>

                          <div className={styles.detailGrid}>
                            <div className={styles.detailItem}>
                              <span className={styles.detailLabel}>当前模型</span>
                              <strong
                                className={styles.detailValue}
                                title={agent.model ?? undefined}
                              >
                                {agent.model ?? '官方默认'}
                              </strong>
                            </div>
                            <div className={styles.detailItem}>
                              <span className={styles.detailLabel}>当前地址</span>
                              <code
                                className={styles.detailCode}
                                data-empty={agent.baseUrl ? undefined : 'true'}
                                title={agent.baseUrl ?? undefined}
                              >
                                {agent.baseUrl ?? (connected ? '—' : '未接入')}
                              </code>
                            </div>
                            <div className={styles.detailItem}>
                              <span className={styles.detailLabel}>MCP 工具</span>
                              <strong className={styles.detailValue} title={mcpSummary}>
                                {mcpSummary}
                              </strong>
                            </div>
                          </div>

                          {agent.error ? (
                            <div className={styles.errorBox} role="alert">
                              <CircleAlert size={14} strokeWidth={1.8} aria-hidden="true" />
                              <span>{agent.error}</span>
                            </div>
                          ) : null}

                          {agent.configFiles.length > 0 ? (
                            <div className={styles.configStrip}>
                              <span className={styles.configLabel}>配置文件</span>
                              <div className={styles.configPaths}>
                                {agent.configFiles.map((path, index) => {
                                  const key = `path:${agent.id}:${index}`
                                  const pathCopied = copiedKey === key
                                  return (
                                    <div key={path} className={styles.configRow}>
                                      <FolderOpen
                                        size={13}
                                        strokeWidth={1.8}
                                        aria-hidden="true"
                                      />
                                      <code className={styles.configPath} title={path}>
                                        {path}
                                      </code>
                                      <button
                                        type="button"
                                        className={styles.configCopyBtn}
                                        data-copied={pathCopied ? 'true' : undefined}
                                        aria-label={`复制 ${agent.name} 配置文件路径`}
                                        title={pathCopied ? '已复制' : '复制路径'}
                                        onClick={() =>
                                          void handleCopy(agent.name, key, path, '配置文件路径')
                                        }
                                      >
                                        {pathCopied ? (
                                          <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                                        ) : (
                                          <Copy size={13} strokeWidth={1.8} aria-hidden="true" />
                                        )}
                                      </button>
                                    </div>
                                  )
                                })}
                              </div>
                            </div>
                          ) : null}
                        </div>
                      </div>
                    </div>
                  </article>
                )
              })}
            </div>
          )}

          {undetected.length > 0 ? (
            <section
              className={styles.installSection}
              aria-label="安装其他 Agent"
              style={{ viewTransitionName: 'agent-install-section' } as CSSProperties}
            >
              <div className={styles.installHead}>
                <h2 className={styles.installTitle}>
                  安装其他 Agent
                  <span className={styles.installCount}>{undetected.length}</span>
                </h2>
                <p className={styles.installSub}>
                  运行安装命令，或复制桌面应用官网地址下载；安装并运行一次后，点击「重新检测」即可显示。
                </p>
              </div>
              <div className={styles.installList}>
                {undetected.map((agent) => {
                  const commands = getInstallCommands(agent.id)
                  return (
                    <div key={agent.id} className={styles.installRow} data-agent-id={agent.id}>
                      <div className={styles.installWho}>
                        <span className={styles.installLogo} data-agent={agent.id} aria-hidden="true">
                          <AgentLogo id={agent.id} size={18} />
                        </span>
                        <div className={styles.installText}>
                          <strong className={styles.installName}>{agent.name}</strong>
                          <span className={styles.installDesc}>{agent.description}</span>
                        </div>
                      </div>
                      <div className={styles.commands}>
                        {commands.map((cmd, index) => {
                          const key = `${agent.id}:${index}`
                          const copied = copiedKey === key
                          return (
                            <div key={key} className={styles.commandLine}>
                              <span className={styles.shellLabel}>{cmd.via}</span>
                              <div className={styles.commandBox}>
                                <code className={styles.commandCode} title={cmd.command}>
                                  {cmd.command}
                                </code>
                                <button
                                  type="button"
                                  className={styles.copyBtn}
                                  data-copied={copied ? 'true' : undefined}
                                  aria-label={`复制 ${agent.name} 的 ${cmd.via} 信息`}
                                  title={copied ? '已复制' : cmd.command.startsWith('http') ? '复制官网地址' : '复制命令'}
                                  onClick={() => void handleCopy(agent.name, key, cmd.command)}
                                >
                                  {copied ? (
                                    <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                                  ) : (
                                    <Copy size={13} strokeWidth={1.8} aria-hidden="true" />
                                  )}
                                </button>
                              </div>
                            </div>
                          )
                        })}
                      </div>
                    </div>
                  )
                })}
              </div>
            </section>
          ) : null}
        </>
      )}
    </div>
  )
}
