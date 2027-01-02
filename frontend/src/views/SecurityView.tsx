import { useEffect, useState } from 'react'
import { Inbox, RefreshCw, ShieldCheck } from 'lucide-react'
import {
  fetchPluginProviders,
  fetchUsage,
  fetchUsageRequests,
  type PluginProviderInfo,
  type PublicProvider,
  type UsageRange,
  type UsageRecord,
  type UsageRequestSecurityFilter,
  type UsageSummary,
} from '@/api/client'
import { UsageRequestDetailDialog } from '@/components/UsageRequestDetailDialog'
import { Button, Tabs } from '@/ui'
import { errorText } from '@/utils/errors'
import { formatInteger } from '@/utils/usage'
import {
  estimateRequestCost,
  formatRequestDateTime,
  requestProviderMeta,
} from '@/utils/usageRequest'
import styles from './SecurityView.module.css'

interface SecurityViewProps {
  providers: PublicProvider[]
}

type SecurityActionFilter = Exclude<UsageRequestSecurityFilter, 'all'>

const RANGE_OPTIONS: Array<{ value: UsageRange; label: string }> = [
  { value: '24h', label: '24 小时' },
  { value: '7d', label: '7 天' },
  { value: '30d', label: '30 天' },
  { value: 'all', label: '全部' },
]

const RANGE_LABELS: Record<UsageRange, string> = {
  '24h': '24 小时内',
  '7d': '最近 7 天',
  '30d': '最近 30 天',
  all: '全部时间',
}

const FILTER_OPTIONS: Array<{ value: SecurityActionFilter; label: string }> = [
  { value: 'hit', label: '全部命中' },
  { value: 'masked', label: '脱敏' },
  { value: 'warned', label: '提醒' },
  { value: 'blocked', label: '拦截' },
]

const FILTER_LABELS: Record<SecurityActionFilter, string> = {
  hit: '防护命中',
  masked: '脱敏',
  warned: '提醒',
  blocked: '拦截',
}

const ACTION_LABELS: Record<string, string> = {
  mask: '脱敏',
  warn: '提醒',
  block: '拦截',
}

const PAGE_SIZE = 50

function requestRowKey(record: UsageRecord): string {
  return [
    record.requestId ?? '',
    record.timestampMs,
    record.providerId,
    record.model,
    record.upstreamModel,
    record.status,
    record.durationMs,
  ].join(':')
}

function actionLabel(action: string): string {
  return ACTION_LABELS[action.trim().toLowerCase()] ?? action
}

export function SecurityView({ providers }: SecurityViewProps) {
  const [range, setRange] = useState<UsageRange>('7d')
  const [filter, setFilter] = useState<SecurityActionFilter>('hit')
  const [summary, setSummary] = useState<UsageSummary | null>(null)
  const [summaryLoading, setSummaryLoading] = useState(true)
  const [summaryError, setSummaryError] = useState<string | null>(null)
  const [requests, setRequests] = useState<UsageRecord[]>([])
  const [requestTotal, setRequestTotal] = useState(0)
  const [requestsLoading, setRequestsLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [requestsError, setRequestsError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  const [detailRecord, setDetailRecord] = useState<UsageRecord | null>(null)
  const [pluginProviders, setPluginProviders] = useState<PluginProviderInfo[]>([])

  useEffect(() => {
    let cancelled = false
    fetchPluginProviders()
      .then((catalog) => {
        if (!cancelled && catalog.state === 'ready') {
          setPluginProviders(catalog.providers)
        }
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [])

  useEffect(() => {
    let cancelled = false
    setSummaryLoading(true)
    setSummaryError(null)
    fetchUsage(range)
      .then((next) => {
        if (!cancelled) setSummary(next)
      })
      .catch((err: unknown) => {
        if (!cancelled) setSummaryError(`读取防护概览失败：${errorText(err)}`)
      })
      .finally(() => {
        if (!cancelled) setSummaryLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [range, reloadKey])

  useEffect(() => {
    let cancelled = false
    setRequests([])
    setRequestTotal(0)
    setRequestsLoading(true)
    setRequestsError(null)
    fetchUsageRequests(range, PAGE_SIZE, 0, filter)
      .then((page) => {
        if (cancelled) return
        setRequests(page.items)
        setRequestTotal(page.total)
      })
      .catch((err: unknown) => {
        if (!cancelled) setRequestsError(`读取防护记录失败：${errorText(err)}`)
      })
      .finally(() => {
        if (!cancelled) setRequestsLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [range, filter, reloadKey])

  const handleRangeChange = (next: UsageRange) => {
    setRange(next)
    setDetailRecord(null)
  }

  const handleLoadMore = async () => {
    if (loadingMore) return
    setLoadingMore(true)
    setRequestsError(null)
    try {
      const page = await fetchUsageRequests(range, PAGE_SIZE, requests.length, filter)
      setRequests((prev) => {
        const seen = new Set(prev.map(requestRowKey))
        return [...prev, ...page.items.filter((item) => !seen.has(requestRowKey(item)))]
      })
      setRequestTotal(page.total)
    } catch (err: unknown) {
      setRequestsError(`加载更多防护记录失败：${errorText(err)}`)
    } finally {
      setLoadingMore(false)
    }
  }

  const detailMeta = detailRecord
    ? requestProviderMeta(detailRecord.providerId, providers, pluginProviders)
    : null
  const detailCost = detailRecord ? estimateRequestCost(detailRecord, providers) : null

  const masked = summary?.securityMasked ?? 0
  const warned = summary?.securityWarned ?? 0
  const blocked = summary?.securityBlocked ?? 0
  const stats = [
    {
      value: 'masked' as const,
      label: '脱敏',
      count: masked,
      hint: '敏感内容替换后发往上游',
    },
    {
      value: 'warned' as const,
      label: '提醒',
      count: warned,
      hint: '命中规则后按提醒放行',
    },
    {
      value: 'blocked' as const,
      label: '拦截',
      count: blocked,
      hint: '命中规则后阻止请求发送',
    },
  ]
  const totalActions = masked + warned + blocked
  const filterLabel = FILTER_LABELS[filter]
  const refreshing = summaryLoading || requestsLoading

  return (
    <div className={`anim ${styles.page}`}>
      <div className={styles.toolbar}>
        <div className={styles.toolbarLead}>
          <span className={styles.toolbarLabel}>
            <ShieldCheck size={14} strokeWidth={1.9} aria-hidden="true" />
            安全防护
          </span>
          <span className={styles.toolbarHint}>
            观察经过网关的请求在脱敏、提醒与拦截上的命中情况，规则配置位于「设置 → 安全防护」。
          </span>
        </div>
        <div className={styles.toolbarActions}>
          <Tabs
            options={RANGE_OPTIONS}
            value={range}
            onChange={(value) => handleRangeChange(value as UsageRange)}
            label="统计时间范围"
          />
          <Button
            type="button"
            variant="ghost"
            size="sm"
            iconOnly
            aria-label="刷新安全防护记录"
            title="刷新"
            disabled={refreshing}
            onClick={() => setReloadKey((key) => key + 1)}
          >
            <RefreshCw size={14} strokeWidth={1.8} aria-hidden="true" />
          </Button>
        </div>
      </div>

      {summaryError ? <p className={styles.errorLine}>{summaryError}</p> : null}

      <section className={styles.statsGrid} aria-label="安全防护概览">
        {stats.map((stat) => {
          const active = filter === stat.value
          return (
            <button
              key={stat.value}
              type="button"
              className={styles.statCard}
              data-active={active ? 'true' : undefined}
              data-tone={stat.value}
              aria-pressed={active}
              title={active ? `取消仅看${stat.label}` : `仅看${stat.label}命中的请求`}
              onClick={() => setFilter((current) => (current === stat.value ? 'hit' : stat.value))}
            >
              <span className={styles.statLabel}>{stat.label}</span>
              <strong className={styles.statValue}>
                {summaryLoading && !summary ? '—' : formatInteger(stat.count)}
              </strong>
              <span className={styles.statHint}>{stat.hint}</span>
            </button>
          )
        })}
        <div className={styles.statCard} data-static="true">
          <span className={styles.statLabel}>命中动作合计</span>
          <strong className={styles.statValue}>
            {summaryLoading && !summary ? '—' : formatInteger(totalActions)}
          </strong>
          <span className={styles.statHint}>
            {summary ? `统计范围内共 ${formatInteger(summary.totalRequests)} 次请求` : '按当前时间范围统计'}
          </span>
        </div>
      </section>

      <section className={styles.card} aria-labelledby="security-list-title">
        <div className={styles.cardHead}>
          <div>
            <div className={styles.titleRow}>
              <h2 id="security-list-title" className={styles.cardTitle}>
                防护命中记录
              </h2>
              <span className={styles.countPill}>{formatInteger(requestTotal)} 条</span>
            </div>
            <p className={styles.cardSub}>
              按时间倒序；仅显示命中脱敏、提醒或拦截的请求，点击任意一行查看命中详情。
            </p>
          </div>
          <Tabs
            options={FILTER_OPTIONS}
            value={filter}
            onChange={(value) => setFilter(value as SecurityActionFilter)}
            label="防护动作筛选"
          />
        </div>

        {requestsLoading && requests.length === 0 ? (
          <div className={styles.tableEmpty}>
            <strong>加载防护记录</strong>
            <p>正在读取请求记录</p>
          </div>
        ) : requests.length === 0 && requestsError ? (
          <div className={styles.tableEmpty}>
            <span className={styles.tableEmptyIcon} aria-hidden="true">
              <Inbox size={18} strokeWidth={1.7} />
            </span>
            <strong>无法读取防护记录</strong>
            <p>{requestsError}</p>
            <Button
              type="button"
              variant="secondary"
              size="sm"
              onClick={() => setReloadKey((key) => key + 1)}
            >
              重试
            </Button>
          </div>
        ) : requests.length === 0 ? (
          <div className={styles.tableEmpty}>
            <span className={styles.tableEmptyIcon} aria-hidden="true">
              <ShieldCheck size={18} strokeWidth={1.7} />
            </span>
            <strong>
              {RANGE_LABELS[range]}没有{filterLabel}记录
            </strong>
            <p>请求命中脱敏、提醒或拦截后会显示在这里；可切换时间范围或防护动作查看。</p>
          </div>
        ) : (
          <>
            <div className={styles.tableScroll}>
              <table className={`${styles.table} ${styles.reqTable}`}>
                <colgroup>
                  <col className={styles.colTime} />
                  <col className={styles.colAgent} />
                  <col />
                  <col className={styles.colProvider} />
                  <col className={styles.colActions} />
                  <col className={styles.colHits} />
                </colgroup>
                <thead>
                  <tr>
                    <th scope="col">时间</th>
                    <th scope="col">Agent</th>
                    <th scope="col">模型</th>
                    <th scope="col">供应商</th>
                    <th scope="col">防护动作</th>
                    <th scope="col">命中类型</th>
                  </tr>
                </thead>
                <tbody>
                  {requests.map((record) => {
                    const meta = requestProviderMeta(
                      record.providerId,
                      providers,
                      pluginProviders,
                    )
                    const security = record.security
                    const maskedCount = security?.masked ?? 0
                    const warnedCount = security?.warned ?? 0
                    const blockedCount = security?.blocked ?? 0
                    return (
                      <tr
                        key={requestRowKey(record)}
                        className={styles.reqRow}
                        tabIndex={0}
                        onClick={() => setDetailRecord(record)}
                        onKeyDown={(event) => {
                          if (event.key === 'Enter' || event.key === ' ') {
                            event.preventDefault()
                            setDetailRecord(record)
                          }
                        }}
                        aria-label={`查看防护命中详情：${record.model}`}
                      >
                        <td className={styles.reqTime} title={formatRequestDateTime(record.timestampMs)}>
                          {formatRequestDateTime(record.timestampMs)}
                        </td>
                        <td>{record.agent?.trim() || <span className={styles.muted}>—</span>}</td>
                        <td>
                          <div className={styles.modelCell}>
                            <span className={styles.modelName} title={record.model}>
                              {record.model}
                            </span>
                            {record.upstreamModel && record.upstreamModel !== record.model ? (
                              <span className={styles.subValue} title={record.upstreamModel}>
                                上游 {record.upstreamModel}
                              </span>
                            ) : null}
                          </div>
                        </td>
                        <td title={record.providerId}>{meta.name}</td>
                        <td>
                          <div className={styles.actionChips}>
                            {maskedCount > 0 ? (
                              <span className={styles.actionChip} data-tone="masked">
                                脱敏 {formatInteger(maskedCount)}
                              </span>
                            ) : null}
                            {warnedCount > 0 ? (
                              <span className={styles.actionChip} data-tone="warned">
                                提醒 {formatInteger(warnedCount)}
                              </span>
                            ) : null}
                            {blockedCount > 0 ? (
                              <span className={styles.actionChip} data-tone="blocked">
                                拦截 {formatInteger(blockedCount)}
                              </span>
                            ) : null}
                          </div>
                        </td>
                        <td>
                          {security?.hits && security.hits.length > 0 ? (
                            <div className={styles.hitChips}>
                              {security.hits.map((hit) => (
                                <span
                                  key={`${hit.kind}-${hit.action}`}
                                  className={styles.hitChip}
                                  title={`${hit.kind} × ${hit.count}（${actionLabel(hit.action)}）`}
                                >
                                  {hit.kind}
                                  <em>× {hit.count}</em>
                                  <small>{actionLabel(hit.action)}</small>
                                </span>
                              ))}
                            </div>
                          ) : (
                            <span className={styles.muted}>—</span>
                          )}
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
            <div className={styles.reqFooter}>
              <span className={styles.reqCount}>
                已显示 {formatInteger(requests.length)} / 共 {formatInteger(requestTotal)} 条
              </span>
              {requestsError ? <span className={styles.reqError}>{requestsError}</span> : null}
              {requests.length < requestTotal ? (
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleLoadMore()}
                  disabled={loadingMore}
                >
                  {loadingMore ? '加载中' : '加载更多'}
                </Button>
              ) : null}
            </div>
          </>
        )}
      </section>

      <UsageRequestDetailDialog
        record={detailRecord}
        meta={detailMeta}
        cost={detailCost}
        showSecurity
        onClose={() => setDetailRecord(null)}
      />
    </div>
  )
}
