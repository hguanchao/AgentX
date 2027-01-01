import { useEffect, useId, useRef, useState } from 'react'
import { Activity, Database, Gauge, Inbox, Layers, Timer } from 'lucide-react'
import {
  fetchPluginProviders,
  fetchUsageRequests,
  type PluginProviderInfo,
  type PublicProvider,
  type UsageRange,
  type UsageRecord,
  type UsageSummary,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { Button } from '@/ui'
import { UsageHeatmapCard } from '@/components/UsageHeatmapCard'
import { UsageRequestDetailDialog } from '@/components/UsageRequestDetailDialog'
import { UsageTrendCard } from '@/components/UsageTrendCard'
import {
  formatCompact,
  formatDuration,
  formatInteger,
  formatShare,
  formatThroughput,
} from '@/utils/usage'
import {
  estimateRequestCost,
  formatCost,
  formatRequestDateTime,
  formatRequestDuration,
  formatRequestShortDate,
  formatRequestSpeed,
  formatRequestTime,
  protocolLabel,
  requestCacheHitRate,
  requestProviderMeta,
} from '@/utils/usageRequest'
import styles from './UsageView.module.css'

function displayAccount(account: string | null | undefined): string {
  if (!account) return '未记录账号'
  const value = account.trim()
  if (value.includes('@phone.local')) {
    const local = value.split('@')[0] ?? value
    return `手机账号 · ${local.slice(-6)}`
  }
  if (value.startsWith('iam::')) {
    const tail = value.split(':').filter(Boolean).pop() ?? value
    return `IAM · ${tail}`
  }
  if (value.length <= 22) return value
  return `${value.slice(0, 21)}…`
}

interface UsageViewProps {
  summary: UsageSummary
  providers: PublicProvider[]
  range: UsageRange
  endpoint: string
}

const RANGE_LABELS: Record<UsageRange, string> = {
  '24h': '24 小时',
  '7d': '最近 7 天',
  '30d': '最近 30 天',
  all: '全部时间',
}

const RANGE_EMPTY_TITLE: Record<UsageRange, string> = {
  '24h': '24 小时内还没有请求记录',
  '7d': '最近 7 天还没有请求记录',
  '30d': '最近 30 天还没有请求记录',
  all: '还没有请求记录',
}

const REQUEST_PAGE_SIZE = 50

const CAPABILITY_KIND_LABELS: Record<string, string> = {
  vision: '识图',
  image: '生图',
  video: '视频',
  speech: '语音',
  stt: '语音转文字',
  tts: '文字转语音',
  search: '联网搜索',
}

function MiniSparkline({
  values,
  tone,
  label,
}: {
  values: Array<number | null>
  tone: string
  label: string
}) {
  const gradientId = useId().replace(/:/g, '')
  const numeric = values.filter((value): value is number => value !== null && Number.isFinite(value))
  const points = values
    .map((value, index) => {
      if (value === null || !Number.isFinite(value)) return null
      return { value, index }
    })
    .filter((item): item is { value: number; index: number } => item !== null)

  if (numeric.length < 2 || points.length < 2) {
    return <div className={styles.sparkPlaceholder} aria-hidden="true" />
  }

  const width = 240
  const height = 32
  const pad = 3
  const min = Math.min(...numeric)
  const max = Math.max(...numeric)
  const span = max - min || 1
  const lastIndex = Math.max(1, values.length - 1)
  const coords = points.map(({ value, index }) => ({
    x: (index / lastIndex) * width,
    y: height - pad - ((value - min) / span) * (height - pad * 2),
  }))
  const line = coords
    .map((point, index) => `${index === 0 ? 'M' : 'L'} ${point.x.toFixed(1)} ${point.y.toFixed(1)}`)
    .join(' ')
  const first = coords[0]
  const last = coords[coords.length - 1]
  if (!first || !last) return <div className={styles.sparkPlaceholder} aria-hidden="true" />
  const area = `${line} L ${last.x.toFixed(1)} ${height} L ${first.x.toFixed(1)} ${height} Z`

  return (
    <svg
      className={styles.spark}
      viewBox={`0 0 ${width} ${height}`}
      preserveAspectRatio="none"
      role="img"
      aria-label={label}
    >
      <defs>
        <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" style={{ stopColor: tone, stopOpacity: 0.24 }} />
          <stop offset="100%" style={{ stopColor: tone, stopOpacity: 0 }} />
        </linearGradient>
      </defs>
      <path d={area} fill={`url(#${gradientId})`} />
      <path
        d={line}
        fill="none"
        stroke={tone}
        strokeWidth={1.6}
        strokeLinecap="round"
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  )
}

export function UsageView({ summary, providers, range, endpoint }: UsageViewProps) {
  const [pluginProviders, setPluginProviders] = useState<PluginProviderInfo[]>([])
  const [requests, setRequests] = useState<UsageRecord[]>([])
  const [requestTotal, setRequestTotal] = useState(0)
  const [requestsLoading, setRequestsLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [requestsError, setRequestsError] = useState<string | null>(null)
  const [requestReloadKey, setRequestReloadKey] = useState(0)
  const [detailRecord, setDetailRecord] = useState<UsageRecord | null>(null)
  const loadedRangeRef = useRef<UsageRange | null>(null)

  useEffect(() => {
    let cancelled = false
    const load = async () => {
      try {
        const catalog = await fetchPluginProviders()
        if (!cancelled && catalog.state === 'ready') {
          setPluginProviders(catalog.providers)
        }
      } catch {
        // 插件目录暂不可用时保持普通供应商映射。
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

  useEffect(() => {
    let cancelled = false
    const rangeChanged = loadedRangeRef.current !== range
    loadedRangeRef.current = range
    if (rangeChanged) {
      setRequests([])
      setRequestTotal(0)
      setDetailRecord(null)
    }
    setRequestsLoading(true)
    setRequestsError(null)
    fetchUsageRequests(range, REQUEST_PAGE_SIZE, 0)
      .then((page) => {
        if (cancelled) return
        setRequests(page.items)
        setRequestTotal(page.total)
      })
      .catch((error: unknown) => {
        if (cancelled) return
        const reason = error instanceof Error ? error.message : '未知错误'
        setRequestsError(`请求列表加载失败：${reason}`)
      })
      .finally(() => {
        if (!cancelled) setRequestsLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [range, requestReloadKey, summary.totalRequests])

  const handleLoadMore = async () => {
    if (loadingMore) return
    setLoadingMore(true)
    setRequestsError(null)
    try {
      const page = await fetchUsageRequests(range, REQUEST_PAGE_SIZE, requests.length)
      setRequests((prev) => {
        const seen = new Set(prev.map((item) => `${item.timestampMs}-${item.providerId}`))
        const appended = page.items.filter(
          (item) => !seen.has(`${item.timestampMs}-${item.providerId}`),
        )
        return [...prev, ...appended]
      })
      setRequestTotal(page.total)
    } catch (error: unknown) {
      const reason = error instanceof Error ? error.message : '未知错误'
      setRequestsError(`加载更多请求失败：${reason}`)
    } finally {
      setLoadingMore(false)
    }
  }

  const detailMeta = detailRecord
    ? requestProviderMeta(detailRecord.providerId, providers, pluginProviders)
    : null
  const detailCost = detailRecord ? estimateRequestCost(detailRecord, providers) : null

  const successRequests = Math.min(
    summary.totalRequests,
    summary.successRequests ?? summary.totalRequests,
  )
  const failedRequests = Math.max(0, summary.totalRequests - successRequests)
  const successRate = summary.totalRequests > 0 ? (successRequests / summary.totalRequests) * 100 : 0
  const promptTokens = summary.promptTokens
  const cacheHitRate =
    promptTokens > 0 ? Math.min(100, (summary.cacheReadTokens / promptTokens) * 100) : 0
  const cacheWriteRate =
    promptTokens > 0 ? Math.min(100, (summary.cacheWriteTokens / promptTokens) * 100) : 0
  const averageDurationMs =
    summary.successRequests > 0
      ? summary.successDurationMs / summary.successRequests
      : summary.avgDurationMs
  const duration = formatDuration(averageDurationMs)
  const throughput = formatThroughput(summary.completionTokens, summary.successDurationMs ?? 0)

  const tokenSegments = [
    {
      id: 'input',
      label: '普通输入',
      value: Math.max(0, promptTokens - summary.cacheReadTokens - summary.cacheWriteTokens),
      color: 'var(--ax-color-primary)',
    },
    { id: 'cacheRead', label: '缓存读取', value: summary.cacheReadTokens, color: 'var(--ax-color-success)' },
    { id: 'cacheWrite', label: '缓存写入', value: summary.cacheWriteTokens, color: 'var(--ax-color-warning)' },
    { id: 'output', label: '输出', value: summary.completionTokens, color: 'var(--ax-color-danger)' },
  ]
  const tokenCompositionTotal = tokenSegments.reduce((sum, segment) => sum + segment.value, 0)
  const heroTokenValue =
    summary.totalTokens < 1_000_000_000_000
      ? formatInteger(summary.totalTokens)
      : formatCompact(summary.totalTokens)
  const failedRate =
    summary.totalRequests > 0 ? Math.min(100, (failedRequests / summary.totalRequests) * 100) : 0
  const latencySeries = (summary.timeline ?? []).map((point) =>
    point.successRequests > 0 ? point.successDurationMs / point.successRequests : null,
  )
  const speedSeries = (summary.timeline ?? []).map((point) =>
    point.completionTokens > 0 && point.successDurationMs > 0
      ? point.completionTokens / (point.successDurationMs / 1000)
      : null,
  )

  const heatmapHasActivity = (summary.heatmap ?? []).some((day) => day.requests > 0)
  const hasAnyData = summary.totalRequests > 0 || heatmapHasActivity
  const timeline = summary.timeline ?? []
  const heatmap = summary.heatmap ?? []

  return (
    <div className={`anim ${styles.page}`}>
      <section className={styles.kpiArea} aria-label="用量核心指标">
        <article className={styles.heroCard}>
          <div className={styles.heroHead}>
            <span className={styles.cardLabel}>
              <span className={styles.labelIcon} aria-hidden="true">
                <Layers size={15} strokeWidth={1.9} />
              </span>
              Token 消耗
            </span>
            <span className={styles.rangePill}>{RANGE_LABELS[range]}</span>
          </div>

          <div className={styles.heroValue} title={`${formatInteger(summary.totalTokens)} Token`}>
            <strong>{heroTokenValue}</strong>
            <small>Token</small>
          </div>
          <p className={styles.heroSub}>
            输入 {formatCompact(promptTokens)} · 输出 {formatCompact(summary.completionTokens)}
          </p>

          <div className={styles.heroComp}>
            <div className={styles.compHead}>
              <span>Token 构成</span>
              <span>占比</span>
            </div>
            <div
              className={styles.stackBar}
              aria-hidden="true"
              title={tokenSegments
                .map((segment) => `${segment.label} ${formatInteger(segment.value)}`)
                .join(' · ')}
            >
              {tokenCompositionTotal > 0
                ? tokenSegments
                    .filter((segment) => segment.value > 0)
                    .map((segment) => (
                      <i
                        key={segment.id}
                        style={{ flexGrow: segment.value, background: segment.color }}
                      />
                    ))
                : null}
            </div>
            <div className={styles.compGrid}>
              {tokenSegments.map((segment) => {
                const percent =
                  tokenCompositionTotal > 0 ? (segment.value / tokenCompositionTotal) * 100 : 0
                return (
                  <div
                    key={segment.id}
                    className={styles.compItem}
                    title={`${segment.label} ${formatInteger(segment.value)} Token`}
                  >
                    <i style={{ background: segment.color }} aria-hidden="true" />
                    <span className={styles.compName}>{segment.label}</span>
                    <span className={styles.compValue}>{formatCompact(segment.value)}</span>
                    <em>{formatShare(percent)}</em>
                  </div>
                )
              })}
            </div>
          </div>
        </article>

        <div className={styles.metricGrid}>
          <article className={`${styles.metricCard} ${styles.toneRequests}`}>
            <div className={styles.metricHead}>
              <span className={styles.cardLabel}>
                <span className={styles.labelIcon} aria-hidden="true">
                  <Activity size={15} strokeWidth={1.9} />
                </span>
                请求总数
              </span>
              <span className={styles.metricBadge}>{formatShare(successRate)} 成功</span>
            </div>
            <div
              className={styles.metricValue}
              title={`${formatInteger(summary.totalRequests)} 次请求`}
            >
              {formatInteger(summary.totalRequests)}
              <small>次</small>
            </div>
            <div className={styles.metricFoot}>
              <div className={styles.splitBar} aria-hidden="true">
                {successRate > 0 ? (
                  <i className={styles.requestSuccessFill} style={{ width: `${successRate}%` }} />
                ) : null}
                {failedRate > 0 ? (
                  <i className={styles.requestFailFill} style={{ width: `${failedRate}%` }} />
                ) : null}
              </div>
              <div className={styles.footLine}>
                <span>成功 {formatInteger(successRequests)}</span>
                <span>失败 {formatInteger(failedRequests)}</span>
              </div>
            </div>
          </article>

          <article className={`${styles.metricCard} ${styles.toneCache}`}>
            <div className={styles.metricHead}>
              <span className={styles.cardLabel}>
                <span className={styles.labelIcon} aria-hidden="true">
                  <Database size={15} strokeWidth={1.9} />
                </span>
                缓存命中率
              </span>
              <span className={styles.metricBadge}>读取 / 输入</span>
            </div>
            <div className={styles.metricValue}>{formatShare(cacheHitRate)}</div>
            <div className={styles.metricFoot}>
              <div className={styles.splitBar} aria-hidden="true">
                {cacheHitRate > 0 ? (
                  <i className={styles.cacheReadFill} style={{ width: `${cacheHitRate}%` }} />
                ) : null}
                {cacheWriteRate > 0 ? (
                  <i className={styles.cacheWriteFill} style={{ width: `${cacheWriteRate}%` }} />
                ) : null}
              </div>
              <div className={styles.footLine}>
                <span>读取 {formatCompact(summary.cacheReadTokens)}</span>
                <span>写入 {formatCompact(summary.cacheWriteTokens)}</span>
              </div>
            </div>
          </article>

          <article className={`${styles.metricCard} ${styles.toneLatency}`}>
            <div className={styles.metricHead}>
              <span className={styles.cardLabel}>
                <span className={styles.labelIcon} aria-hidden="true">
                  <Timer size={15} strokeWidth={1.9} />
                </span>
                平均延迟
              </span>
              <span className={styles.metricBadge}>成功请求均值</span>
            </div>
            <div className={styles.metricValue}>
              {duration.value}
              <small>{duration.unit}</small>
            </div>
            <div className={styles.sparkWrap}>
              <MiniSparkline values={latencySeries} tone="var(--ax-color-danger)" label="平均延迟趋势" />
            </div>
          </article>

          <article className={`${styles.metricCard} ${styles.toneSpeed}`}>
            <div className={styles.metricHead}>
              <span className={styles.cardLabel}>
                <span className={styles.labelIcon} aria-hidden="true">
                  <Gauge size={15} strokeWidth={1.9} />
                </span>
                输出速度
              </span>
              <span className={styles.metricBadge}>按耗时估算</span>
            </div>
            <div className={styles.metricValue}>
              {throughput ? (
                <>
                  {throughput.value}
                  <small>{throughput.unit}</small>
                </>
              ) : (
                <span className={styles.metricMuted}>—</span>
              )}
            </div>
            <div className={styles.sparkWrap}>
              <MiniSparkline values={speedSeries} tone="var(--ax-color-primary)" label="输出速度趋势" />
            </div>
          </article>
        </div>
      </section>

      {!hasAnyData ? (
        <section
          className={`${styles.card} ${styles.emptyCard}`}
          aria-labelledby="usage-empty-title"
        >
          <div className={styles.empty}>
            <span className={styles.emptyIcon} aria-hidden="true">
              <Inbox size={22} strokeWidth={1.7} />
            </span>
            <strong id="usage-empty-title" className={styles.emptyTitle}>
              {RANGE_EMPTY_TITLE[range]}
            </strong>
            <p className={styles.emptyText}>
              把客户端请求地址指向本地网关后，请求量与 Token 消耗会自动记录在这里。
            </p>
            <div className={styles.emptyEndpoint}>
              <span className={styles.emptyEndpointLabel}>客户端接入地址</span>
              <div className={styles.endpointRow}>
                <code>{endpoint}</code>
                <CopyButton value={endpoint} label="复制地址" />
              </div>
            </div>
          </div>
        </section>
      ) : (
        <>
          <UsageTrendCard points={timeline} range={range} />
          <UsageHeatmapCard days={heatmap} />

          <section className={`${styles.card} ${styles.tableCard}`} aria-labelledby="usage-table-title">
            <div className={styles.cardHead}>
              <div>
                <div className={styles.titleRow}>
                  <h2 id="usage-table-title" className={styles.cardTitle}>
                    请求列表
                  </h2>
                  <span className={styles.countPill}>{formatInteger(requestTotal)} 条</span>
                </div>
                <p className={styles.cardSub}>
                  按时间倒序；点击任意一行查看请求详情，首字耗时仅统计流式请求
                </p>
              </div>
            </div>

            {requestsLoading && requests.length === 0 ? (
              <div className={styles.tableEmpty}>
                <strong>加载请求列表</strong>
                <p>正在读取用量记录</p>
              </div>
            ) : requests.length === 0 && requestsError ? (
              <div className={styles.tableEmpty}>
                <span className={styles.tableEmptyIcon} aria-hidden="true">
                  <Inbox size={18} strokeWidth={1.7} />
                </span>
                <strong>{RANGE_EMPTY_TITLE[range]}</strong>
                <p>{requestsError}</p>
                <Button
                  type="button"
                   variant="secondary" size="sm"
                  onClick={() => setRequestReloadKey((key) => key + 1)}
                >
                  重试
                </Button>
              </div>
            ) : requests.length === 0 ? (
              <div className={styles.tableEmpty}>
                <span className={styles.tableEmptyIcon} aria-hidden="true">
                  <Inbox size={18} strokeWidth={1.7} />
                </span>
                <strong>{RANGE_EMPTY_TITLE[range]}</strong>
                <p>上方热力图保留了历史活跃记录，切换时间范围可查看对应明细。</p>
              </div>
            ) : (
              <>
                <div className={styles.tableScroll}>
                  <table className={`${styles.table} ${styles.reqTable}`}>
                    <colgroup>
                      <col className={styles.colTime} />
                      <col />
                      <col className={styles.colProvider} />
                      <col className={styles.colTokens} />
                      <col className={styles.colDuration} />
                      <col className={styles.colCost} />
                      <col className={styles.colStatus} />
                    </colgroup>
                    <thead>
                      <tr>
                        <th scope="col">时间</th>
                        <th scope="col">模型</th>
                        <th scope="col">供应商</th>
                        <th scope="col" className={styles.num}>
                          Token 输入 / 输出
                        </th>
                        <th scope="col" className={styles.num}>
                          耗时
                        </th>
                        <th scope="col" className={styles.num}>
                          费用
                        </th>
                        <th scope="col">状态</th>
                      </tr>
                    </thead>
                    <tbody>
                      {requests.map((record, index) => {
                        const meta = requestProviderMeta(
                          record.providerId,
                          providers,
                          pluginProviders,
                        )
                        const cost = estimateRequestCost(record, providers)
                        const cacheRate = requestCacheHitRate(record)
                        const success = record.status >= 200 && record.status < 300
                        const showCost = cost && (success || cost.value > 0)
                        const protocol = protocolLabel(meta.protocol)
                        return (
                          <tr
                            key={`${record.timestampMs}-${record.providerId}-${index}`}
                            className={styles.reqRow}
                            tabIndex={0}
                            onClick={() => setDetailRecord(record)}
                            onKeyDown={(event) => {
                              if (event.key === 'Enter' || event.key === ' ') {
                                event.preventDefault()
                                setDetailRecord(record)
                              }
                            }}
                            aria-label={`查看请求详情：${record.model}`}
                          >
                            <td
                              className={styles.reqTime}
                              title={formatRequestDateTime(record.timestampMs)}
                            >
                              <span className={styles.reqTimeMain}>
                                {formatRequestTime(record.timestampMs)}
                              </span>
                              <span className={styles.reqDate}>
                                {formatRequestShortDate(record.timestampMs)}
                              </span>
                            </td>
                            <td className={styles.reqModelCell}>
                              <span className={styles.reqModel} title={record.model}>
                                {record.model}
                              </span>
                              <span className={styles.reqModelSub}>
                                {record.kind && record.kind !== 'chat' ? (
                                  <span className={styles.kindTag}>
                                    {CAPABILITY_KIND_LABELS[record.kind] ?? record.kind}
                                  </span>
                                ) : null}
                                {record.agent ? (
                                  <span className={styles.agentTag}>{record.agent}</span>
                                ) : null}
                                {record.upstreamModel &&
                                record.upstreamModel !== record.model ? (
                                  <span
                                    className={styles.reqUpstream}
                                    title={`实际模型：${record.upstreamModel}`}
                                  >
                                    → {record.upstreamModel}
                                  </span>
                                ) : null}
                              </span>
                            </td>
                            <td>
                              <div className={styles.providerCell}>
                                <span
                                  className={styles.providerDot}
                                  style={{ background: meta.accent }}
                                  aria-hidden="true"
                                />
                                <div className={styles.reqProviderMeta}>
                                  <div className={styles.reqProviderName} title={meta.name}>
                                    <span>{meta.name}</span>
                                    {meta.removed ? (
                                      <span className={styles.removed}>已删除</span>
                                    ) : null}
                                  </div>
                                  <div className={styles.reqProviderSub}>
                                    {protocol ? (
                                      <span className={styles.protocolPill}>{protocol}</span>
                                    ) : null}
                                    <span
                                      className={styles.reqAccount}
                                      title={record.account ?? undefined}
                                    >
                                      {displayAccount(record.account)}
                                    </span>
                                  </div>
                                </div>
                              </div>
                            </td>
                            <td
                              className={`${styles.num} ${styles.reqMetricCell}`}
                              title={`输入 ${formatInteger(record.promptTokens)} Token · 输出 ${formatInteger(record.completionTokens)} Token${
                                cacheRate == null
                                  ? ''
                                  : ` · 缓存命中率 ${formatShare(cacheRate)}`
                              }`}
                            >
                              <span className={styles.reqTokenPair}>
                                {formatCompact(record.promptTokens)}
                                <em>/</em>
                                {formatCompact(record.completionTokens)}
                              </span>
                              {cacheRate != null ? (
                                <span className={styles.reqSubValue}>
                                  缓存 {formatShare(cacheRate)}
                                </span>
                              ) : null}
                            </td>
                            <td
                              className={`${styles.num} ${styles.reqMetricCell}`}
                              title={`总耗时 ${formatRequestDuration(record.durationMs)}${
                                record.firstTokenMs != null
                                  ? ` · 首字 ${formatRequestDuration(record.firstTokenMs)}`
                                  : ''
                              } · 速度 ${formatRequestSpeed(record.completionTokens, record.durationMs)}`}
                            >
                              <span className={styles.reqDuration}>
                                {formatRequestDuration(record.durationMs)}
                              </span>
                              {record.firstTokenMs != null ? (
                                <span className={styles.reqSubValue}>
                                  首字 {formatRequestDuration(record.firstTokenMs)}
                                </span>
                              ) : record.stream ? (
                                <span className={styles.reqSubValue}>首字未记录</span>
                              ) : null}
                            </td>
                            <td
                              className={styles.num}
                              title={
                                showCost
                                  ? '按当前模型价格估算'
                                  : success
                                    ? '未配置模型价格'
                                    : '失败请求未产生计费'
                              }
                            >
                              {showCost ? (
                                <span className={styles.costText}>{formatCost(cost.value)}</span>
                              ) : (
                                <span className={styles.muted}>—</span>
                              )}
                            </td>
                            <td>
                              <div className={styles.statusCell}>
                                <div className={styles.statusMain}>
                                  <span
                                    className={`${styles.statusChip} ${
                                      success ? styles.statusOk : styles.statusFail
                                    }`}
                                    title={record.error ?? `HTTP ${record.status}`}
                                  >
                                    <i className={styles.statusDot} aria-hidden="true" />
                                    {success ? '成功' : '失败'}
                                  </span>
                                  {!success ? (
                                    <span className={styles.statusCode}>
                                      {record.status > 0 ? `HTTP ${record.status}` : '无响应'}
                                    </span>
                                  ) : null}
                                  {record.security &&
                                  record.security.masked +
                                    record.security.warned +
                                    record.security.blocked >
                                    0 ? (
                                    <span
                                      className={styles.protectionBadge}
                                      title={(record.security.hits ?? [])
                                        .map(
                                          (hit) =>
                                            `${hit.kind} × ${hit.count}（${hit.action}）`,
                                        )
                                        .join('\n')}
                                    >
                                      防护{' '}
                                      {record.security.masked +
                                        record.security.warned +
                                        record.security.blocked}
                                    </span>
                                  ) : null}
                                </div>
                                {!success && record.error ? (
                                  <span className={styles.statusError} title={record.error}>
                                    {record.error}
                                  </span>
                                ) : null}
                              </div>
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
                       variant="secondary" size="sm"
                      onClick={handleLoadMore}
                      disabled={loadingMore}
                    >
                      {loadingMore ? '加载中' : '加载更多'}
                    </Button>
                  ) : null}
                </div>
              </>
            )}
          </section>
        </>
      )}
      <UsageRequestDetailDialog
        record={detailRecord}
        meta={detailMeta}
        cost={detailCost}
        onClose={() => setDetailRecord(null)}
      />
    </div>
  )
}