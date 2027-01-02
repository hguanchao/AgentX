import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ChevronDown,
  FolderOpen,
  MessagesSquare,
  RefreshCw,
  Search,
  X,
} from 'lucide-react'
import {
  fetchSessionDetail,
  fetchSessions,
  type AgentSessionInfo,
  type SessionDetail,
  type SessionsPayload,
} from '@/api/client'
import { ClaudeLogo, CodexLogo, QoderLogo } from '@/components/BrandLogos'
import { CopyButton } from '@/components/CopyButton'
import { useSlashSearchFocus } from '@/hooks/useSlashSearchFocus'
import { Button, Input, StateView, Tabs, useToast } from '@/ui'
import { formatInteger } from '@/utils/usage'
import styles from './SessionsView.module.css'

interface SessionsViewProps {
  online?: boolean
  onGoAgents?: () => void
}

type DetailState =
  | { status: 'loading' }
  | { status: 'ready'; detail: SessionDetail }
  | { status: 'error'; message: string }

const MINUTE_MS = 60_000
const HOUR_MS = 60 * MINUTE_MS
const DAY_MS = 24 * HOUR_MS

function sessionKey(session: Pick<AgentSessionInfo, 'agent' | 'id'>): string {
  return `${session.agent}:${session.id}`
}

function formatTokenCount(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '0'
  const trim = (text: string) => text.replace(/\.0+$/, '').replace(/(\.\d*?)0+$/, '$1')
  if (value >= 1_000_000_000) return `${trim((value / 1_000_000_000).toFixed(2))}B`
  if (value >= 1_000_000) return `${trim((value / 1_000_000).toFixed(2))}M`
  if (value >= 1_000) return `${trim((value / 1_000).toFixed(1))}K`
  return String(Math.round(value))
}

function formatRelativeTime(ms: number): string {
  const diff = Math.max(0, Date.now() - ms)
  if (diff < MINUTE_MS) return '刚刚'
  if (diff < HOUR_MS) return `${Math.floor(diff / MINUTE_MS)} 分钟前`
  if (diff < DAY_MS) return `${Math.floor(diff / HOUR_MS)} 小时前`
  if (diff < 7 * DAY_MS) return `${Math.floor(diff / DAY_MS)} 天前`
  const date = new Date(ms)
  const now = new Date()
  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1} 月 ${date.getDate()} 日`
  }
  return `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()}`
}

function pathBaseName(path: string | null): string | null {
  if (!path) return null
  const parts = path.split(/[\\/]/).filter(Boolean)
  return parts.length > 0 ? (parts[parts.length - 1] ?? path) : path
}

function AgentMark({ agent, size = 16 }: { agent: string; size?: number }) {
  if (agent === 'codex') return <CodexLogo size={size} />
  if (agent === 'qoder' || agent === 'qoder-cn') return <QoderLogo size={size} />
  if (agent === 'claude-code') return <ClaudeLogo size={size} />
  return <MessagesSquare size={size} strokeWidth={1.8} aria-hidden="true" />
}

function modelChain(session: AgentSessionInfo): string {
  if (session.models.length === 0) return '未知模型'
  return session.models.join(' → ')
}

interface SessionsViewCache {
  data: SessionsPayload | null
  error: string | null
  agentFilter: string
  query: string
  expandedKey: string | null
  collapsedGroups: Record<string, boolean>
  details: Record<string, DetailState>
}

// Kept for the lifetime of the WebView so switching views reuses the loaded
// list, filters, collapse state and expanded conversation details.
const sessionsViewCache: SessionsViewCache = {
  data: null,
  error: null,
  agentFilter: 'all',
  query: '',
  expandedKey: null,
  collapsedGroups: {},
  details: {},
}

function sameSessions(left: SessionsPayload, right: SessionsPayload): boolean {
  return (
    JSON.stringify(left.sources) === JSON.stringify(right.sources) &&
    JSON.stringify(left.sessions) === JSON.stringify(right.sessions)
  )
}

type LoadMode = 'initial' | 'refresh' | 'revalidate'
type LoadResult = { ok: true } | { ok: false; message: string }

export function SessionsView({ online = true, onGoAgents }: SessionsViewProps) {
  const { showToast } = useToast()
  const [data, setDataState] = useState<SessionsPayload | null>(() => sessionsViewCache.data)
  const [loading, setLoading] = useState(() => sessionsViewCache.data === null)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setErrorState] = useState<string | null>(() => sessionsViewCache.error)
  const [agentFilter, setAgentFilterState] = useState(() => sessionsViewCache.agentFilter)
  const [query, setQueryState] = useState(() => sessionsViewCache.query)
  const [expandedKey, setExpandedKeyState] = useState<string | null>(
    () => sessionsViewCache.expandedKey,
  )
  const [collapsedGroups, setCollapsedGroupsState] = useState<Record<string, boolean>>(
    () => sessionsViewCache.collapsedGroups,
  )
  const [details, setDetailsState] = useState<Record<string, DetailState>>(
    () => sessionsViewCache.details,
  )
  const requestSeq = useRef(0)
  const searchRef = useRef<HTMLInputElement>(null)
  useSlashSearchFocus(searchRef)

  const storeData = useCallback((next: SessionsPayload) => {
    sessionsViewCache.data = next
    setDataState(next)
  }, [])

  const storeError = useCallback((next: string | null) => {
    sessionsViewCache.error = next
    setErrorState(next)
  }, [])

  const setQuery = useCallback((next: string) => {
    sessionsViewCache.query = next
    setQueryState(next)
  }, [])

  const storeExpandedKey = useCallback((next: string | null) => {
    sessionsViewCache.expandedKey = next
    setExpandedKeyState(next)
  }, [])

  const changeAgentFilter = useCallback((next: string) => {
    if (sessionsViewCache.agentFilter === next) return
    sessionsViewCache.agentFilter = next
    setAgentFilterState(next)
    sessionsViewCache.expandedKey = null
    setExpandedKeyState(null)
  }, [])

  const updateDetails = useCallback(
    (updater: (prev: Record<string, DetailState>) => Record<string, DetailState>) => {
      setDetailsState((prev) => {
        const next = updater(prev)
        sessionsViewCache.details = next
        return next
      })
    },
    [],
  )

  const load = useCallback(
    async (mode: LoadMode = 'initial'): Promise<LoadResult | null> => {
      const seq = ++requestSeq.current
      if (mode === 'refresh') setRefreshing(true)
      if (mode === 'initial' && sessionsViewCache.data === null) setLoading(true)
      try {
        const payload = await fetchSessions()
        if (seq !== requestSeq.current) return null
        const previous = sessionsViewCache.data
        if (!previous || !sameSessions(previous, payload)) storeData(payload)
        if (sessionsViewCache.error !== null) storeError(null)

        const currentFilter = sessionsViewCache.agentFilter
        if (
          currentFilter !== 'all' &&
          !payload.sources.some(
            (source) => source.id === currentFilter && source.sessionCount > 0,
          )
        ) {
          sessionsViewCache.agentFilter = 'all'
          sessionsViewCache.expandedKey = null
          setAgentFilterState('all')
          setExpandedKeyState(null)
        }
        return { ok: true }
      } catch (err) {
        if (seq !== requestSeq.current) return null
        const message = err instanceof Error ? err.message : String(err)
        // 手动刷新失败由顶部消息提示反馈，保留现有列表，不写入页面错误条。
        if (!(mode === 'refresh' && sessionsViewCache.data !== null)) {
          if (mode !== 'revalidate' || sessionsViewCache.data === null) storeError(message)
        }
        return { ok: false, message }
      } finally {
        if (seq === requestSeq.current) {
          setLoading(false)
          setRefreshing(false)
        }
      }
    },
    [storeData, storeError],
  )

  const handleRefresh = useCallback(async () => {
    const result = await load('refresh')
    if (!result) return
    if (result.ok) showToast('success', '会话列表已刷新')
    else showToast('error', `刷新会话失败：${result.message}`)
  }, [load, showToast])

  useEffect(() => {
    void load(sessionsViewCache.data ? 'revalidate' : 'initial')
    const timer = window.setInterval(() => {
      if (!document.hidden) void load('revalidate')
    }, 15_000)
    return () => {
      requestSeq.current += 1
      window.clearInterval(timer)
    }
  }, [load])

  const tabs = useMemo(() => {
    const sources = (data?.sources ?? []).filter((source) => source.sessionCount > 0)
    return [
      { id: 'all', label: '全部', count: data?.sessions.length ?? 0 },
      ...sources.map((source) => ({
        id: source.id,
        label: source.label,
        count: source.sessionCount,
      })),
    ]
  }, [data])

  const filteredSessions = useMemo(() => {
    const list = data?.sessions ?? []
    const needle = query.trim().toLowerCase()
    return list.filter((session) => {
      if (agentFilter !== 'all' && session.agent !== agentFilter) return false
      if (!needle) return true
      const haystack = [
        session.id,
        session.title,
        session.agentLabel,
        session.cwd ?? '',
        ...session.models,
      ]
        .join('\n')
        .toLowerCase()
      return haystack.includes(needle)
    })
  }, [agentFilter, data, query])

  const groupedSessions = useMemo(() => {
    const order = (data?.sources ?? []).map((source) => source.id)
    const groups = new Map<string, AgentSessionInfo[]>()
    for (const session of filteredSessions) {
      const existing = groups.get(session.agent)
      if (existing) existing.push(session)
      else groups.set(session.agent, [session])
    }
    return [...groups.entries()]
      .sort(([a], [b]) => {
        const ai = order.indexOf(a)
        const bi = order.indexOf(b)
        return (ai === -1 ? Number.MAX_SAFE_INTEGER : ai) - (bi === -1 ? Number.MAX_SAFE_INTEGER : bi)
      })
      .map(([agent, sessions]) => ({
        agent,
        label: sessions[0]?.agentLabel ?? agent,
        sessions,
        totalTokens: sessions.reduce((sum, session) => sum + session.usage.totalTokens, 0),
      }))
  }, [data, filteredSessions])

  const visibleTotalTokens = useMemo(
    () => filteredSessions.reduce((sum, session) => sum + session.usage.totalTokens, 0),
    [filteredSessions],
  )

  const toggleGroup = useCallback((group: string) => {
    setCollapsedGroupsState((prev) => {
      const next = { ...prev, [group]: !prev[group] }
      sessionsViewCache.collapsedGroups = next
      return next
    })
  }, [])

  const loadDetail = useCallback(
    async (session: AgentSessionInfo) => {
      const key = sessionKey(session)
      updateDetails((prev) => ({ ...prev, [key]: { status: 'loading' } }))
      try {
        const detail = await fetchSessionDetail(session.agent, session.id)
        updateDetails((prev) => ({ ...prev, [key]: { status: 'ready', detail } }))
      } catch (err) {
        updateDetails((prev) => ({
          ...prev,
          [key]: { status: 'error', message: err instanceof Error ? err.message : String(err) },
        }))
      }
    },
    [updateDetails],
  )

  const toggleSession = useCallback(
    (session: AgentSessionInfo) => {
      const key = sessionKey(session)
      if (expandedKey === key) {
        storeExpandedKey(null)
        return
      }
      storeExpandedKey(key)
      if (!details[key]) void loadDetail(session)
    },
    [details, expandedKey, loadDetail, storeExpandedKey],
  )

  const hasSessions = (data?.sessions.length ?? 0) > 0
  const hasFilter = agentFilter !== 'all' || query.trim().length > 0
  const showEmpty = !loading && !error && !hasSessions
  const showNoMatch = !loading && !error && hasSessions && filteredSessions.length === 0

  return (
    <div className={`anim ${styles.page}`}>
      <section className={styles.toolbar} aria-label="会话筛选">
        <Tabs
          variant="tabs"
          label="按 Agent 筛选会话"
          value={agentFilter}
          onChange={changeAgentFilter}
          options={tabs.map((tab) => ({
            value: tab.id,
            label: (
              <>
                {tab.id !== 'all' ? (
                  <span className={styles.tabIcon} aria-hidden="true">
                    <AgentMark agent={tab.id} size={14} />
                  </span>
                ) : null}
                <span>{tab.label}</span>
                <span className={styles.tabCount}>{formatInteger(tab.count)}</span>
              </>
            ),
          }))}
        />

        <div className={styles.toolbarRight}>
          <Input
            ref={searchRef}
            type="search"
            size="sm"
            wrapperClassName={styles.search}
            prefix={<Search size={15} strokeWidth={1.8} aria-hidden="true" />}
            suffix={
              query ? (
                <button
                  type="button"
                  className={styles.clearSearch}
                  aria-label="清空搜索"
                  onClick={() => setQuery('')}
                >
                  <X size={13} strokeWidth={1.9} aria-hidden="true" />
                </button>
              ) : (
                <kbd className={styles.searchKbd} aria-hidden="true">
                  /
                </kbd>
              )
            }
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Escape' && query) {
                event.preventDefault()
                setQuery('')
              }
            }}
            placeholder="搜索会话"
            aria-label="搜索会话"
            spellCheck={false}
          />
          <Button
            type="button"
             variant="secondary" size="sm" iconOnly
            aria-label="刷新会话"
            title="刷新会话"
            disabled={loading || refreshing}
            onClick={() => void handleRefresh()}
          >
            <RefreshCw
              size={15}
              strokeWidth={1.8}
              aria-hidden="true"
              className={refreshing ? styles.spinning : undefined}
            />
          </Button>
        </div>
      </section>

      {error && !data ? (
        <section className={styles.statePanel} role="alert">
          <StateView
            size="md"
            tone="danger"
            icon={<MessagesSquare size={22} strokeWidth={1.7} />}
            title="读取本机会话失败"
            description={error}
            actions={
              <Button type="button" variant="primary" size="md" onClick={() => void load('initial')}>
                重试
              </Button>
            }
          />
        </section>
      ) : null}

      {loading && !data ? (
        <section className={styles.listPanel} aria-label="正在读取本机会话" aria-busy="true">
          <div className={styles.listMeta}>
            <span className={styles.skeletonLine} />
          </div>
          <div className={styles.skeletonRows}>
            {[0, 1, 2, 3, 4].map((item) => (
              <div key={item} className={styles.skeletonRow}>
                <div className={styles.skeletonMain}>
                  <span className={styles.skeletonTitle} />
                  <span className={styles.skeletonSub} />
                </div>
                <div className={styles.skeletonTokens}>
                  <span className={styles.skeletonNumber} />
                  <span className={styles.skeletonSub} />
                </div>
              </div>
            ))}
          </div>
        </section>
      ) : null}

      {showEmpty ? (
        <section className={styles.statePanel}>
          <StateView
            size="md"
            tone="accent"
            icon={<MessagesSquare size={22} strokeWidth={1.7} />}
            title="未发现本地会话"
            description="接入 Claude Code、Codex 或 Qoder 并产生对话后，会话会自动汇总在这里。AgentX 只读取本机已有的会话文件，不会上传或修改对话内容。"
            actions={
              <>
                <Button type="button" variant="primary" size="md" onClick={() => void handleRefresh()}>
                  重新检测
                </Button>
                {onGoAgents ? (
                  <Button type="button" variant="secondary" size="md" onClick={onGoAgents}>
                    前往智能体
                  </Button>
                ) : null}
              </>
            }
          />
        </section>
      ) : null}

      {showNoMatch ? (
        <section className={styles.statePanel}>
          <StateView
            size="md"
            icon={<Search size={21} strokeWidth={1.7} />}
            title="没有匹配的会话"
            description="尝试更换关键词，或切换到其他 Agent 分组。"
            actions={
              <Button
                type="button"
                variant="secondary"
                size="md"
                onClick={() => {
                  setQuery('')
                  changeAgentFilter('all')
                }}
              >
                清除筛选
              </Button>
            }
          />
        </section>
      ) : null}

      {!loading && data && filteredSessions.length > 0 ? (
        <section className={styles.listPanel} aria-label="会话列表">
          <div className={styles.listMeta}>
            <div className={styles.listSummary}>
              <span>
                {hasFilter ? '筛选结果' : '全部会话'} <b>{formatInteger(filteredSessions.length)}</b>
              </span>
              <span className={styles.metaDivider} aria-hidden="true" />
              <span title="仅统计输入（不含缓存）与输出，缓存 Token 单独展示">
                合计（不含缓存） <b>{formatTokenCount(visibleTotalTokens)}</b> Token
              </span>
            </div>
            <span className={styles.dataHint} title="会话数据来自本机 Agent 会话文件，不会上传">
              本机会话文件 · 仅本地读取
            </span>
          </div>

          {groupedSessions.map((group, groupIndex) => {
            const collapsible = agentFilter === 'all'
            const collapsed = collapsible && Boolean(collapsedGroups[group.agent])
            return (
              <div
                key={group.agent}
                className={[
                  styles.group,
                  groupIndex === 0 ? '' : styles.groupSpaced,
                  collapsed ? styles.groupCollapsed : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
              >
                <header className={styles.groupHead}>
                  {collapsible ? (
                    <button
                      type="button"
                      className={styles.groupToggle}
                      aria-expanded={!collapsed}
                      aria-controls={`session-group-${group.agent}`}
                      onClick={() => toggleGroup(group.agent)}
                    >
                      <ChevronDown
                        size={14}
                        strokeWidth={2}
                        aria-hidden="true"
                        className={
                          collapsed
                            ? `${styles.groupChevron} ${styles.groupChevronCollapsed}`
                            : styles.groupChevron
                        }
                      />
                      <span className={styles.groupTitle}>
                        <span className={styles.groupIcon} aria-hidden="true">
                          <AgentMark agent={group.agent} size={15} />
                        </span>
                        <strong>{group.label}</strong>
                        <span className={styles.groupCount}>{group.sessions.length} 个会话</span>
                      </span>
                    </button>
                  ) : (
                    <div className={styles.groupTitle}>
                      <span className={styles.groupIcon} aria-hidden="true">
                        <AgentMark agent={group.agent} size={15} />
                      </span>
                      <strong>{group.label}</strong>
                      <span className={styles.groupCount}>{group.sessions.length} 个会话</span>
                    </div>
                  )}
                  <span className={styles.groupTotal}>
                    {formatTokenCount(group.totalTokens)} Token
                  </span>
                </header>

                {collapsed ? null : (
                  <div className={styles.rows} id={`session-group-${group.agent}`}>
                    {group.sessions.map((session) => {
                  const key = sessionKey(session)
                  const expanded = expandedKey === key
                  const detail = details[key]
                  const modelText = modelChain(session)
                  const folder = pathBaseName(session.cwd)
                  const named = session.title !== session.id
                  const cacheTotal =
                    session.usage.cacheReadTokens + session.usage.cacheWriteTokens

                  return (
                    <div
                      key={key}
                      className={expanded ? `${styles.rowWrap} ${styles.rowWrapOpen}` : styles.rowWrap}
                    >
                      <button
                        type="button"
                        className={styles.row}
                        aria-expanded={expanded}
                        aria-controls={`session-detail-${key}`}
                        onClick={() => toggleSession(session)}
                      >
                        <div className={styles.rowMain}>
                          <div className={styles.rowTitleLine}>
                            <span className={styles.rowTitle} title={session.title || session.id}>
                              {session.title || session.id}
                            </span>
                            {named ? (
                              <span className={styles.rowIdInline} title={session.id}>
                                {session.id.slice(0, 8)}
                              </span>
                            ) : null}
                            {session.archived ? (
                              <span className={styles.archivedTag}>已归档</span>
                            ) : null}
                          </div>
                          <div className={styles.rowSub}>
                            <span className={styles.rowTime}>
                              {formatRelativeTime(session.updatedAtMs)}
                            </span>
                            <span className={styles.dot} aria-hidden="true" />
                            <span className={styles.rowModels} title={modelText}>
                              {modelText}
                            </span>
                            {folder ? (
                              <>
                                <span className={styles.dot} aria-hidden="true" />
                                <span className={styles.rowFolder} title={session.cwd ?? undefined}>
                                  <FolderOpen size={12} strokeWidth={1.7} aria-hidden="true" />
                                  {folder}
                                </span>
                              </>
                            ) : null}
                          </div>
                        </div>

                        <div className={styles.rowTokens}>
                          <strong
                            className={styles.tokenTotal}
                            title={`输入（不含缓存）+ 输出：${formatInteger(session.usage.totalTokens)} Token`}
                          >
                            {formatTokenCount(session.usage.totalTokens)}
                          </strong>
                          <span
                            className={styles.tokenBreak}
                            title="主数值为输入（不含缓存）+ 输出；缓存读取与缓存写入单独统计，不计入主数值"
                          >
                            输入 {formatTokenCount(session.usage.promptTokens)} · 输出{' '}
                            {formatTokenCount(session.usage.completionTokens)} · 缓存{' '}
                            {formatTokenCount(cacheTotal)}（不计入）
                          </span>
                        </div>

                        <span className={expanded ? `${styles.chevron} ${styles.chevronOpen}` : styles.chevron} aria-hidden="true">
                          <ChevronDown size={16} strokeWidth={1.9} />
                        </span>
                      </button>

                      {expanded ? (
                        <div className={styles.detail} id={`session-detail-${key}`}>
                          <div className={styles.detailMeta}>
                            <span className={styles.metaId}>
                              <span className={styles.metaLabel}>会话 ID</span>
                              <code>{session.id}</code>
                            </span>
                            <CopyButton value={session.id} label="复制 ID" size="xs" />
                            <span className={styles.metaItem}>
                              <span className={styles.metaLabel}>调用</span>
                              {formatInteger(session.usage.requests)} 次
                            </span>
                            {session.cwd ? (
                              <span className={styles.metaPath} title={session.cwd}>
                                <FolderOpen size={12} strokeWidth={1.7} aria-hidden="true" />
                                <span className={styles.metaPathText}>{session.cwd}</span>
                                <CopyButton value={session.cwd} label="复制路径" size="xs" />
                              </span>
                            ) : null}
                          </div>

                          {!detail || detail.status === 'loading' ? (
                            <div className={styles.detailLoading} role="status">
                              <span className={styles.detailSpinner} aria-hidden="true" />
                              正在读取对话内容…
                            </div>
                          ) : null}

                          {detail?.status === 'error' ? (
                            <div className={styles.detailError} role="alert">
                              <span>读取会话内容失败：{detail.message}</span>
                              <Button
                                type="button"
                                 variant="danger-soft" size="sm"
                                onClick={() => void loadDetail(session)}
                              >
                                重试
                              </Button>
                            </div>
                          ) : null}

                          {detail?.status === 'ready' ? (
                            <>
                              {detail.detail.messages.length > 0 ? (
                                <div className={styles.messages} role="log" aria-label="最近对话内容">
                                  {detail.detail.messages.map((message, index) => (
                                    <div
                                      key={`${message.role}-${index}`}
                                      className={
                                        message.role === 'user'
                                          ? `${styles.message} ${styles.messageUser}`
                                          : `${styles.message} ${styles.messageAssistant}`
                                      }
                                    >
                                      <span className={styles.messageRole}>
                                        {message.role === 'user' ? '你' : '助手'}
                                      </span>
                                      <div className={styles.messageText}>{message.text}</div>
                                    </div>
                                  ))}
                                </div>
                              ) : (
                                <div className={styles.detailEmpty}>该会话没有可显示的文本消息</div>
                              )}
                              {detail.detail.truncated ? (
                                <div className={styles.truncatedNote}>仅显示最近 60 条消息</div>
                              ) : null}
                            </>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  )
                })}
                  </div>
                )}
              </div>
            )
          })}
        </section>
      ) : null}

      {error && data ? (
        <div className={styles.offlineHint} role="alert">
          刷新会话失败：{error}
        </div>
      ) : null}

      {!online ? (
        <div className={styles.offlineHint} role="status">
          本地网关未连接，会话列表可能不是最新数据
        </div>
      ) : null}
    </div>
  )
}
