import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react'
import { TrendingUp } from 'lucide-react'
import type { UsageRange, UsageTimelinePoint } from '@/api/client'
import {
  formatCompact,
  formatInteger,
  formatLocalDate,
  formatShare,
} from '@/utils/usage'
import styles from './UsageTrendCard.module.css'

type TrendMetric = 'tokens' | 'requests' | 'cache'

interface MetricConfig {
  id: TrendMetric
  label: string
  tone: string
}

const METRICS: MetricConfig[] = [
  { id: 'tokens', label: 'Token', tone: 'var(--acc)' },
  { id: 'requests', label: '请求', tone: 'var(--acc-2)' },
  { id: 'cache', label: '缓存命中率', tone: 'var(--amber)' },
]

const DEFAULT_METRIC = METRICS[0]!

const RANGE_META: Record<UsageRange, { label: string; cadence: string }> = {
  '24h': { label: '24 小时', cadence: '按小时聚合' },
  '7d': { label: '最近 7 天', cadence: '按天聚合' },
  '30d': { label: '最近 30 天', cadence: '按天聚合' },
  all: { label: '全部时间', cadence: '按天聚合' },
}

const CHART_HEIGHT = 292
const MARGIN = { top: 22, right: 18, bottom: 34, left: 52 }

interface Point {
  x: number
  y: number
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value))
}

function niceCeil(value: number): number {
  if (!Number.isFinite(value) || value <= 1) return 1
  const exponent = Math.floor(Math.log10(value))
  const fraction = value / 10 ** exponent
  const nice = fraction <= 1 ? 1 : fraction <= 2 ? 2 : fraction <= 5 ? 5 : 10
  return nice * 10 ** exponent
}

function metricValue(point: UsageTimelinePoint, metric: TrendMetric): number {
  if (metric === 'tokens') return point.totalTokens
  if (metric === 'requests') return point.requests
  return point.promptTokens > 0
    ? Math.min(100, (point.cacheReadTokens / point.promptTokens) * 100)
    : 0
}

function formatMetricValue(metric: TrendMetric, value: number, precise = false): string {
  if (metric === 'tokens') return formatCompact(value)
  if (metric === 'requests') {
    if (!precise) return formatInteger(value)
    return Number.isInteger(value) ? formatInteger(value) : value.toFixed(1)
  }
  return formatShare(value)
}

function formatAxisTick(metric: TrendMetric, value: number): string {
  if (metric === 'tokens') return formatCompact(value)
  if (metric === 'requests') {
    return Number.isInteger(value) ? formatInteger(value) : value.toFixed(1)
  }
  return `${Math.round(value)}%`
}

function bucketLabel(startMs: number, range: UsageRange): string {
  const date = new Date(startMs)
  if (range === '24h') {
    return `${String(date.getHours()).padStart(2, '0')}:00`
  }
  return `${date.getMonth() + 1}/${date.getDate()}`
}

function bucketTitle(startMs: number, range: UsageRange): string {
  const date = new Date(startMs)
  if (range === '24h') {
    const hour = date.getHours()
    const nextHour = String((hour + 1) % 24).padStart(2, '0')
    return `${date.getMonth() + 1}月${date.getDate()}日 ${String(hour).padStart(2, '0')}:00–${nextHour}:00`
  }
  return formatLocalDate(startMs)
}

function buildSmoothPath(points: Point[], top: number, bottom: number): string {
  if (points.length === 0) return ''
  if (points.length === 1) return `M ${points[0]!.x} ${points[0]!.y}`
  const tension = 0.16
  let path = `M ${points[0]!.x} ${points[0]!.y}`
  for (let index = 0; index < points.length - 1; index += 1) {
    const p1 = points[index]!
    const p2 = points[index + 1]!
    const p0 = points[index - 1] ?? p1
    const p3 = points[index + 2] ?? p2
    const c1x = p1.x + (p2.x - p0.x) * tension
    const c1y = clamp(p1.y + (p2.y - p0.y) * tension, top, bottom)
    const c2x = p2.x - (p3.x - p1.x) * tension
    const c2y = clamp(p2.y - (p3.y - p1.y) * tension, top, bottom)
    path += ` C ${c1x} ${c1y}, ${c2x} ${c2y}, ${p2.x} ${p2.y}`
  }
  return path
}

function useElementWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null)
  const [width, setWidth] = useState(0)

  useEffect(() => {
    const element = ref.current
    if (!element) return
    const update = () => {
      const next = Math.round(element.getBoundingClientRect().width)
      if (next > 0) setWidth(next)
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  return [ref, width] as const
}

interface UsageTrendCardProps {
  points: UsageTimelinePoint[]
  range: UsageRange
}

interface HoverState {
  index: number
  x: number
  y: number
}

export function UsageTrendCard({ points, range }: UsageTrendCardProps) {
  const [metric, setMetric] = useState<TrendMetric>('tokens')
  const [hover, setHover] = useState<HoverState | null>(null)
  const [chartRef, measuredWidth] = useElementWidth<HTMLDivElement>()
  const gradientId = useId().replace(/:/g, '')
  const titleId = 'usage-trend-title'

  const config = METRICS.find((item) => item.id === metric) ?? DEFAULT_METRIC
  const meta = RANGE_META[range]
  const values = useMemo(() => points.map((point) => metricValue(point, metric)), [points, metric])
  const hasData = points.length > 0 && points.some((point) => point.requests > 0)
  const maxValue = values.length > 0 ? Math.max(...values) : 0
  const yMax = metric === 'cache' ? 100 : niceCeil(Math.max(maxValue * 1.12, 1))
  const yTicks =
    metric === 'cache'
      ? [0, 25, 50, 75, 100]
      : [0, 1, 2, 3, 4].map((step) => (yMax * step) / 4)

  const chartWidth = measuredWidth > 0 ? measuredWidth : 720
  const innerWidth = Math.max(1, chartWidth - MARGIN.left - MARGIN.right)
  const innerHeight = CHART_HEIGHT - MARGIN.top - MARGIN.bottom
  const baseline = MARGIN.top + innerHeight
  const coords = useMemo<Point[]>(() => {
    if (points.length === 0) return []
    return values.map((value, index) => ({
      x:
        points.length === 1
          ? MARGIN.left + innerWidth / 2
          : MARGIN.left + (index / (points.length - 1)) * innerWidth,
      y: baseline - (clamp(value, 0, yMax) / yMax) * innerHeight,
    }))
  }, [values, points.length, innerWidth, innerHeight, baseline, yMax])

  const linePath = useMemo(
    () => buildSmoothPath(coords, MARGIN.top, baseline),
    [coords, baseline],
  )
  const areaPath = useMemo(() => {
    if (coords.length === 0) return ''
    const first = coords[0]
    const last = coords[coords.length - 1]
    if (!first || !last) return ''
    return `${linePath} L ${last.x} ${baseline} L ${first.x} ${baseline} Z`
  }, [coords, linePath, baseline])

  const tickCount = chartWidth < 520 ? 4 : chartWidth < 760 ? 5 : 7
  const tickIndices = useMemo(() => {
    const count = points.length
    if (count <= 0) return []
    if (range === '24h' && count === 24) return [0, 4, 8, 12, 16, 20, 23]
    if (count <= tickCount) return points.map((_, index) => index)
    const indices = new Set<number>()
    for (let step = 0; step < tickCount; step += 1) {
      indices.add(Math.round((step * (count - 1)) / (tickCount - 1)))
    }
    return [...indices].sort((a, b) => a - b)
  }, [points, tickCount, range])

  useEffect(() => {
    setHover(null)
  }, [metric, range, points.length])

  const handlePointerMove = (event: ReactPointerEvent<SVGRectElement>) => {
    const area = chartRef.current
    if (!area || coords.length === 0) return
    const rect = area.getBoundingClientRect()
    const localX = event.clientX - rect.left
    const ratio = clamp((localX - MARGIN.left) / innerWidth, 0, 1)
    const index = points.length === 1 ? 0 : Math.round(ratio * (points.length - 1))
    const point = coords[index]
    if (point) setHover({ index, x: point.x, y: point.y })
  }

  const hoverData = hover ? points[hover.index] : undefined
  const hoverValue = hover ? values[hover.index] : undefined
  const hoverPoint =
    hoverData && hoverValue !== undefined ? { point: hoverData, value: hoverValue } : null
  const hoverX = hover ? clamp(hover.x, 104, chartWidth - 104) : 0
  const hoverBelow = hover ? hover.y < 128 : false

  const insightStats = useMemo(() => {
    if (points.length === 0) return []
    let peakIndex = 0
    let sum = 0
    for (let index = 0; index < values.length; index += 1) {
      const value = values[index] ?? 0
      sum += value
      if (value > (values[peakIndex] ?? 0)) peakIndex = index
    }
    const lastIndex = points.length - 1
    const peakPoint = points[peakIndex]
    const lastPoint = points[lastIndex]
    if (!peakPoint || !lastPoint) return []
    const avg = sum / points.length
    return [
      {
        label: '峰值',
        value: formatMetricValue(metric, values[peakIndex] ?? 0),
        sub: bucketTitle(peakPoint.startMs, range),
      },
      {
        label: '区间均值',
        value: formatMetricValue(metric, avg, true),
        sub: range === '24h' ? '每小时平均' : '每日平均',
      },
      {
        label: '最新',
        value: formatMetricValue(metric, values[lastIndex] ?? 0),
        sub: bucketTitle(lastPoint.startMs, range),
      },
    ]
  }, [points, values, metric, range])

  return (
    <section className={styles.card} aria-labelledby={titleId}>
      <div className={styles.head}>
        <div className={styles.heading}>
          <div className={styles.titleRow}>
            <h2 id={titleId} className={styles.title}>
              用量趋势
            </h2>
            <span className={styles.rangeTag}>{meta.label}</span>
          </div>
          <p className={styles.sub}>
            {meta.cadence} · 折线展示随时间变化的用量起伏，悬停查看每个时间片的明细
          </p>
        </div>
        <div className={styles.tabs} role="tablist" aria-label="趋势指标">
          {METRICS.map((item) => {
            const active = metric === item.id
            return (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={active}
                className={active ? `${styles.tab} ${styles.tabActive}` : styles.tab}
                onClick={() => setMetric(item.id)}
              >
                {item.label}
              </button>
            )
          })}
        </div>
      </div>

      {hasData ? (
        <div className={styles.body}>
          <div className={styles.chartArea} ref={chartRef}>
            <svg
              className={styles.svg}
              width={chartWidth}
              height={CHART_HEIGHT}
              viewBox={`0 0 ${chartWidth} ${CHART_HEIGHT}`}
              role="img"
              aria-label={`${config.label} 用量趋势折线图`}
            >
              <defs>
                <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" style={{ stopColor: config.tone, stopOpacity: 0.28 }} />
                  <stop offset="100%" style={{ stopColor: config.tone, stopOpacity: 0 }} />
                </linearGradient>
              </defs>

              {yTicks.map((tick) => {
                const y = baseline - (tick / yMax) * innerHeight
                return (
                  <g key={tick}>
                    <line
                      x1={MARGIN.left}
                      x2={chartWidth - MARGIN.right}
                      y1={y}
                      y2={y}
                      className={styles.gridLine}
                    />
                    <text
                      x={MARGIN.left - 10}
                      y={y + 3.5}
                      textAnchor="end"
                      className={styles.axisText}
                    >
                      {formatAxisTick(metric, tick)}
                    </text>
                  </g>
                )
              })}

              {tickIndices.map((index) => {
                const point = coords[index]
                const bucket = points[index]
                if (!point || !bucket) return null
                const anchor =
                  index === 0 ? 'start' : index === points.length - 1 ? 'end' : 'middle'
                return (
                  <text
                    key={index}
                    x={point.x}
                    y={CHART_HEIGHT - 10}
                    textAnchor={anchor}
                    className={styles.axisText}
                  >
                    {bucketLabel(bucket.startMs, range)}
                  </text>
                )
              })}

              <path d={areaPath} fill={`url(#${gradientId})`} />
              <path
                d={linePath}
                fill="none"
                stroke={config.tone}
                strokeWidth={2.4}
                strokeLinecap="round"
                strokeLinejoin="round"
              />

              {coords.length === 1 && coords[0] ? (
                <circle cx={coords[0].x} cy={coords[0].y} r={4} fill={config.tone} />
              ) : null}

              {hover ? (
                <>
                  <line
                    x1={hover.x}
                    x2={hover.x}
                    y1={MARGIN.top}
                    y2={baseline}
                    className={styles.guideLine}
                  />
                  <circle
                    cx={hover.x}
                    cy={hover.y}
                    r={8}
                    fill={config.tone}
                    opacity={0.16}
                  />
                  <circle
                    cx={hover.x}
                    cy={hover.y}
                    r={4.2}
                    fill="var(--panel)"
                    stroke={config.tone}
                    strokeWidth={2.4}
                  />
                </>
              ) : null}

              <rect
                x={MARGIN.left}
                y={MARGIN.top}
                width={innerWidth}
                height={innerHeight}
                fill="transparent"
                onPointerMove={handlePointerMove}
                onPointerLeave={() => setHover(null)}
              />
            </svg>

            {hover && hoverPoint ? (
              <div
                className={styles.tooltip}
                data-placement={hoverBelow ? 'below' : 'above'}
                style={{ left: hoverX, top: hover.y }}
                role="status"
              >
                <span className={styles.tooltipLabel}>
                  {bucketTitle(hoverPoint.point.startMs, range)}
                </span>
                <div className={styles.tooltipValue}>
                  <strong>{formatMetricValue(metric, hoverPoint.value)}</strong>
                  <span>{config.label}</span>
                </div>
                {metric === 'tokens' ? (
                  <p className={styles.tooltipMeta}>
                    输入 {formatCompact(hoverPoint.point.promptTokens)} · 输出{' '}
                    {formatCompact(hoverPoint.point.completionTokens)} · 缓存读{' '}
                    {formatCompact(hoverPoint.point.cacheReadTokens)}
                  </p>
                ) : null}
                {metric === 'requests' ? (
                  <p className={styles.tooltipMeta}>
                    成功 {formatInteger(hoverPoint.point.successRequests)} · 失败{' '}
                    {formatInteger(
                      Math.max(0, hoverPoint.point.requests - hoverPoint.point.successRequests),
                    )}
                  </p>
                ) : null}
                {metric === 'cache' ? (
                  <p className={styles.tooltipMeta}>
                    缓存读 {formatCompact(hoverPoint.point.cacheReadTokens)} / 输入{' '}
                    {formatCompact(hoverPoint.point.promptTokens)} · 写{' '}
                    {formatCompact(hoverPoint.point.cacheWriteTokens)}
                  </p>
                ) : null}
              </div>
            ) : null}
          </div>

          <aside className={styles.rail} aria-label="区间概览">
            <span className={styles.railEyebrow}>区间概览</span>
            {insightStats.map((stat) => (
              <div key={stat.label} className={styles.railStat}>
                <span className={styles.railLabel}>{stat.label}</span>
                <strong className={styles.railValue}>{stat.value}</strong>
                <em className={styles.railSub}>{stat.sub}</em>
              </div>
            ))}
            <p className={styles.railHint}>悬停折线查看每个时间片的完整明细</p>
          </aside>
        </div>
      ) : (
        <div className={styles.empty}>
          <span className={styles.emptyIcon} aria-hidden="true">
            <TrendingUp size={20} strokeWidth={1.7} />
          </span>
          <strong>该时间范围内暂无请求记录</strong>
          <p>切换时间范围，或把客户端请求地址指向本地网关后再回来查看趋势。</p>
        </div>
      )}
    </section>
  )
}