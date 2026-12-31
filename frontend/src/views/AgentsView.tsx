import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import { flushSync } from 'react-dom'
import * as Select from '@radix-ui/react-select'
import {
  ArrowRight,
  Bot,
  Check,
  ChevronDown,
  CircleAlert,
  Copy,
  FolderOpen,
  Laptop,
  RefreshCw,
  RotateCcw,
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
import { useToast } from '@/components/Toast'
import { Toggle } from '@/components/Toggle'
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
              if (model.protocol) names.push(`${provider.id}/${model.id}`)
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
      showToast('success', `${updated.name} 已接入 AgentX，新会话生效`)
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
        <button
          type="button"
          className={styles.refreshBtn}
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
        </button>
      </div>

      {!loading && models.length === 0 ? (
        <section className={styles.noModelBar} aria-label="缺少可用模型">
          <span className={styles.noModelIcon} aria-hidden="true">
            <CircleAlert size={17} strokeWidth={1.8} />
          </span>
          <div className={styles.noModelCopy}>
            <strong>尚无可用模型</strong>
            <p>请先在「供应商」页添加并启用模型，或登录供应商接入插件，再接入 Agent。</p>
          </div>
          <button type="button" className={styles.linkBtn} onClick={onGoProviders}>
            去配置供应商
            <ArrowRight size={14} strokeWidth={1.9} aria-hidden="true" />
          </button>
        </section>
      ) : null}

      {loading ? (
        <section className={styles.loadingCard}>正在检测本机 Agent 配置…</section>
      ) : loadError && !agents ? (
        <section className={styles.errorCard} role="alert">
          <span className={styles.errorIcon} aria-hidden="true">
            <CircleAlert size={20} strokeWidth={1.7} />
          </span>
          <strong>无法读取本机 Agent 配置</strong>
          <p>{loadError}</p>
          <button type="button" className={styles.retryBtn} onClick={handleRetry}>
            重新检测
          </button>
        </section>
      ) : (
        <>
          {detected.length === 0 ? (
            <section className={styles.emptyCard}>
              <span className={styles.emptyIcon} aria-hidden="true">
                <Bot size={22} strokeWidth={1.7} />
              </span>
              <strong>没有检测到本机 Agent 配置</strong>
              <p>支持 Claude Code、Codex、Gemini CLI、Pi、Qoder、ZCode 与 WorkBuddy。安装并运行一次后，点击「重新检测」。</p>
            </section>
          ) : (
            <div className={styles.agentGrid}>
              {detected.map((agent) => {
                const connected = agent.connected
                const busyHere = busy?.id === agent.id ? busy.action : null
                const busyLabel = busyText(busyHere)
                const restoring = busyHere === 'disconnect'
                const open = Boolean(expandedCards[agent.id])
                const modelValue = selected[agent.id] ?? agent.model ?? ''
                const cardModels =
                  modelValue && !models.includes(modelValue) ? [modelValue, ...models] : models
                const switchDisabled =
                  busy !== null ||
                  Boolean(agent.error) ||
                  (!connected && (!modelValue || cardModels.length === 0))
                const noModels = cardModels.length === 0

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
                        <Toggle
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
                          <div className={styles.statusGrid}>
                            <div className={styles.statusItem}>
                              <span className={styles.fieldLabel}>当前模型</span>
                              <strong title={agent.model ?? undefined}>
                                {agent.model ?? '官方默认'}
                              </strong>
                            </div>
                            <div className={styles.statusItem}>
                              <span className={styles.fieldLabel}>当前地址</span>
                              <code
                                data-empty={agent.baseUrl ? undefined : 'true'}
                                title={agent.baseUrl ?? undefined}
                              >
                                {agent.baseUrl ?? (connected ? '—' : '未接入')}
                              </code>
                            </div>
                          </div>

                          <div className={styles.configBlock}>
                            <span className={styles.fieldLabel}>配置文件</span>
                            <div className={styles.pathList}>
                              {agent.configFiles.map((path, index) => {
                                const key = `path:${agent.id}:${index}`
                                const pathCopied = copiedKey === key
                                return (
                                  <div key={path} className={styles.pathRow}>
                                    <code className={styles.pathChip} title={path}>
                                      <FolderOpen
                                        size={12}
                                        strokeWidth={1.8}
                                        aria-hidden="true"
                                      />
                                      <span className={styles.pathText}>{path}</span>
                                    </code>
                                    <button
                                      type="button"
                                      className={styles.pathCopyBtn}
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

                          {agent.error ? (
                            <div className={styles.errorBox} role="alert">
                              <CircleAlert size={14} strokeWidth={1.8} aria-hidden="true" />
                              <span>{agent.error}</span>
                            </div>
                          ) : null}

                          <div className={styles.controls}>
                            <span className={styles.fieldLabel}>AgentX 模型</span>
                            {noModels ? (
                              <div className={styles.modelEmpty}>
                                <span className={styles.modelEmptyText}>
                                  <CircleAlert size={13} strokeWidth={1.8} aria-hidden="true" />
                                  暂无可用模型
                                </span>
                                <button
                                  type="button"
                                  className={styles.modelEmptyAction}
                                  onClick={onGoProviders}
                                >
                                  去配置供应商
                                  <ArrowRight size={13} strokeWidth={1.9} aria-hidden="true" />
                                </button>
                              </div>
                            ) : (
                              <Select.Root
                                value={modelValue}
                                onValueChange={(value) => handleModelChange(agent, value)}
                                disabled={busy !== null || Boolean(agent.error)}
                              >
                                <Select.Trigger
                                  className={styles.selectTrigger}
                                  aria-label={`${agent.name} 使用的 AgentX 模型`}
                                >
                                  <Select.Value
                                    className={styles.selectValue}
                                    placeholder="选择模型"
                                  />
                                  <Select.Icon className={styles.selectIcon}>
                                    {busyHere === 'model' ? (
                                      <RefreshCw
                                        size={14}
                                        strokeWidth={2}
                                        className={styles.spin}
                                        aria-hidden="true"
                                      />
                                    ) : (
                                      <ChevronDown
                                        size={15}
                                        strokeWidth={1.8}
                                        aria-hidden="true"
                                      />
                                    )}
                                  </Select.Icon>
                                </Select.Trigger>
                                <Select.Portal>
                                  <Select.Content
                                    className={styles.selectContent}
                                    position="popper"
                                    sideOffset={6}
                                    collisionPadding={12}
                                  >
                                    <Select.Viewport className={styles.selectViewport}>
                                      {cardModels.map((model) => (
                                        <Select.Item
                                          key={model}
                                          value={model}
                                          className={styles.selectItem}
                                        >
                                          <Select.ItemText>{model}</Select.ItemText>
                                          <Select.ItemIndicator className={styles.selectIndicator}>
                                            <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                                          </Select.ItemIndicator>
                                        </Select.Item>
                                      ))}
                                    </Select.Viewport>
                                  </Select.Content>
                                </Select.Portal>
                              </Select.Root>
                            )}

                            {!noModels || agent.backupAvailable ? (
                              <div className={styles.controlsFooter}>
                                {!noModels ? (
                                  <p className={styles.detailNote}>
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
                                {agent.backupAvailable ? (
                                  <button
                                    type="button"
                                    className={styles.restoreBtn}
                                    disabled={busy !== null}
                                    onClick={() => void handleRestore(agent)}
                                  >
                                    {restoring ? (
                                      <RefreshCw
                                        size={13}
                                        strokeWidth={2}
                                        className={styles.spin}
                                        aria-hidden="true"
                                      />
                                    ) : (
                                      <RotateCcw
                                        size={13}
                                        strokeWidth={1.9}
                                        aria-hidden="true"
                                      />
                                    )}
                                    {restoring ? '恢复中…' : '恢复原配置'}
                                  </button>
                                ) : null}
                              </div>
                            ) : null}
                          </div>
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
