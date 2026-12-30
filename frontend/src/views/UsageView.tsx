import { useId, useMemo } from 'react'
import { Activity, Database, Gauge, Inbox, Layers, Timer } from 'lucide-react'
import type { PublicProvider, UsageRange, UsageSummary } from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { UsageHeatmapCard } from '@/components/UsageHeatmapCard'
import { UsageTrendCard } from '@/components/UsageTrendCard'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import {
  formatCompact,
  formatDuration,
  formatInteger,
  formatShare,
  formatThroughput,
} from '@/utils/usage'
import styles from './UsageView.module.css'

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

interface ProviderRow {
  providerId: string
  name: string
  protocol: PublicProvider['protocol'] | null
  accent: string
  removed: boolean
  requests: number
  successRequests: number
  promptTokens: number
  completionTokens: number
  totalTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  successDurationMs: number
  share: number
  successRate: number
  cacheHitRate: number
  cacheWriteRate: number
  avgDurationMs: number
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
  const rows = useMemo<ProviderRow[]>(() => {
    const total = summary.totalTokens
    return [...(summary.byProvider ?? [])]
      .map((item) => {
        const meta = providers.find((provider) => provider.id === item.providerId)
        const successRequests = Math.min(item.requests, item.successRequests ?? item.requests)
        const successDurationMs = item.successDurationMs ?? 0
        const promptTokens = item.promptTokens
        return {
          providerId: item.providerId,
          name: meta?.name ?? item.providerId,
          protocol: meta?.protocol ?? null,
          accent: meta?.accent ?? 'var(--txt-3)',
          removed: !meta,
          requests: item.requests,
          successRequests,
          promptTokens,
          completionTokens: item.completionTokens,
          totalTokens: item.totalTokens,
          cacheReadTokens: item.cacheReadTokens,
          cacheWriteTokens: item.cacheWriteTokens,
          successDurationMs,
          share: total > 0 ? (item.totalTokens / total) * 100 : 0,
          successRate: item.requests > 0 ? (successRequests / item.requests) * 100 : 0,
          cacheHitRate:
            promptTokens > 0 ? Math.min(100, (item.cacheReadTokens / promptTokens) * 100) : 0,
          cacheWriteRate:
            promptTokens > 0 ? Math.min(100, (item.cacheWriteTokens / promptTokens) * 100) : 0,
          avgDurationMs: successRequests > 0 ? successDurationMs / successRequests : 0,
        }
      })
      .sort((a, b) => b.totalTokens - a.totalTokens || b.requests - a.requests)
  }, [summary, providers])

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
      color: 'var(--acc)',
    },
    { id: 'cacheRead', label: '缓存读取', value: summary.cacheReadTokens, color: 'var(--acc-2)' },
    { id: 'cacheWrite', label: '缓存写入', value: summary.cacheWriteTokens, color: 'var(--amber)' },
    { id: 'output', label: '输出', value: summary.completionTokens, color: 'var(--rose)' },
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
  const hasAnyData =
    summary.totalRequests > 0 || rows.length > 0 || heatmapHasActivity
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
              <MiniSparkline values={latencySeries} tone="var(--rose)" label="平均延迟趋势" />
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
              <MiniSparkline values={speedSeries} tone="var(--acc)" label="输出速度趋势" />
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
                    供应商明细
                  </h2>
                  <span className={styles.countPill}>{rows.length} 个供应商</span>
                </div>
                <p className={styles.cardSub}>
                  按总 Token 从高到低排序；成功率、平均耗时与输出速度仅统计成功（2xx）请求
                </p>
              </div>
            </div>

            {rows.length === 0 ? (
              <div className={styles.tableEmpty}>
                <span className={styles.tableEmptyIcon} aria-hidden="true">
                  <Inbox size={18} strokeWidth={1.7} />
                </span>
                <strong>{RANGE_EMPTY_TITLE[range]}</strong>
                <p>上方热力图保留了历史活跃记录，切换时间范围可查看对应明细。</p>
              </div>
            ) : (
              <div className={styles.tableScroll}>
                <table className={styles.table}>
                  <thead>
                    <tr>
                      <th scope="col" className={styles.rankCol}>
                        #
                      </th>
                      <th scope="col">供应商</th>
                      <th scope="col" className={styles.num}>
                        请求
                      </th>
                      <th scope="col">总 Token</th>
                      <th scope="col">缓存命中</th>
                      <th scope="col" className={styles.num}>
                        平均耗时
                      </th>
                      <th scope="col" className={styles.num}>
                        输出速度
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((row, index) => {
                      const rowDuration = formatDuration(row.avgDurationMs)
                      const rowThroughput = formatThroughput(
                        row.completionTokens,
                        row.successDurationMs,
                      )
                      return (
                        <tr key={row.providerId}>
                          <td className={styles.rankCell}>
                            {String(index + 1).padStart(2, '0')}
                          </td>
                          <td>
                            <div className={styles.providerCell}>
                              <span
                                className={styles.providerDot}
                                style={{ background: row.accent }}
                                aria-hidden="true"
                              />
                              <div className={styles.providerMeta}>
                                <div className={styles.nameLine}>
                                  <span className={styles.providerName} title={row.name}>
                                    {row.name}
                                  </span>
                                  {row.removed ? (
                                    <span className={styles.removed}>已删除</span>
                                  ) : null}
                                </div>
                                <div className={styles.providerSub}>
                                  {row.protocol ? (
                                    <span className={styles.protocolPill}>
                                      {PROTOCOL_LABELS[row.protocol]}
                                    </span>
                                  ) : (
                                    <span className={styles.mutedSmall}>协议未知</span>
                                  )}
                                </div>
                              </div>
                            </div>
                          </td>
                          <td className={styles.num}>
                            <div className={styles.cellMain}>
                              {formatInteger(row.requests)}
                            </div>
                            <div className={styles.cellSub}>
                              成功 {formatShare(row.successRate)} · 失败{' '}
                              {formatInteger(Math.max(0, row.requests - row.successRequests))}
                            </div>
                          </td>
                          <td className={styles.tokenCell}>
                            <div className={styles.tokenTop}>
                              <strong title={`${formatInteger(row.totalTokens)} Token`}>
                                {formatCompact(row.totalTokens)}
                              </strong>
                              <span>{formatShare(row.share)}</span>
                            </div>
                            <div className={styles.shareTrack} aria-hidden="true">
                              <i
                                style={{
                                  width: `${row.share > 0 ? Math.max(row.share, 2) : 0}%`,
                                }}
                              />
                            </div>
                            <div className={styles.cellSub}>
                              输入 {formatCompact(row.promptTokens)} · 输出{' '}
                              {formatCompact(row.completionTokens)}
                            </div>
                          </td>
                          <td>
                            {row.promptTokens > 0 ? (
                              <>
                                <div className={styles.cacheCellTop}>
                                  <strong>{formatShare(row.cacheHitRate)}</strong>
                                  <span>命中</span>
                                </div>
                                <div className={styles.cacheTrack} aria-hidden="true">
                                  <i
                                    className={styles.cacheReadFill}
                                    style={{ width: `${row.cacheHitRate}%` }}
                                  />
                                  <i
                                    className={styles.cacheWriteFill}
                                    style={{ width: `${row.cacheWriteRate}%` }}
                                  />
                                </div>
                                <div className={styles.cellSub}>
                                  读 {formatCompact(row.cacheReadTokens)} · 写{' '}
                                  {formatCompact(row.cacheWriteTokens)}
                                </div>
                              </>
                            ) : (
                              <span className={styles.muted}>—</span>
                            )}
                          </td>
                          <td className={styles.num}>
                            <span className={styles.metricNum}>{rowDuration.value}</span>
                            <span className={styles.metricUnit}>{rowDuration.unit}</span>
                            <div className={styles.cellSub}>成功请求均值</div>
                          </td>
                          <td className={styles.num}>
                            {rowThroughput ? (
                              <>
                                <span className={styles.metricNum}>{rowThroughput.value}</span>
                                <span className={styles.metricUnit}>{rowThroughput.unit}</span>
                                <div className={styles.cellSub}>按总耗时估算</div>
                              </>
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
            )}
          </section>
        </>
      )}
    </div>
  )
}