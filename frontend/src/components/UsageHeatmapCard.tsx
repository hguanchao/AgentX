import { useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import type { UsageHeatmapDay } from '@/api/client'
import { formatCompact, formatDateKey, formatInteger } from '@/utils/usage'
import styles from './UsageHeatmapCard.module.css'

type HeatMetric = 'tokens' | 'requests'

const METRICS: Array<{ id: HeatMetric; label: string }> = [
  { id: 'tokens', label: 'Token' },
  { id: 'requests', label: '请求' },
]

const WEEKDAYS = ['一', '', '三', '', '五', '', '日']

function metricValue(day: UsageHeatmapDay, metric: HeatMetric): number {
  return metric === 'tokens' ? day.totalTokens : day.requests
}

function shortDate(dateKey: string): string {
  const [, month, day] = dateKey.split('-')
  if (!month || !day) return dateKey
  return `${Number(month)}月${Number(day)}日`
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value))
}

interface HeatTip {
  day: UsageHeatmapDay
  x: number
  y: number
}

interface UsageHeatmapCardProps {
  days: UsageHeatmapDay[]
}

export function UsageHeatmapCard({ days }: UsageHeatmapCardProps) {
  const [metric, setMetric] = useState<HeatMetric>('tokens')
  const [tip, setTip] = useState<HeatTip | null>(null)
  const bodyRef = useRef<HTMLDivElement>(null)
  const titleId = 'usage-heatmap-title'

  const weeks = useMemo(() => {
    const chunks: UsageHeatmapDay[][] = []
    for (let index = 0; index < days.length; index += 7) {
      chunks.push(days.slice(index, index + 7))
    }
    return chunks
  }, [days])

  const monthLabels = useMemo(() => {
    const labels: Array<string | null> = weeks.map(() => null)
    const firstWeek = weeks[0]
    if (!firstWeek) return labels
    // The first column can straddle two months; label the dominant one so the
    // next month's label never collides with it.
    const counts = new Map<number, number>()
    for (const day of firstWeek) {
      if (day.future) continue
      const month = Number(day.date.slice(5, 7))
      if (!Number.isFinite(month)) continue
      counts.set(month, (counts.get(month) ?? 0) + 1)
    }
    let lastMonth = -1
    let dominantMonth = -1
    let dominantCount = -1
    for (const [month, count] of counts) {
      if (count > dominantCount) {
        dominantMonth = month
        dominantCount = count
      }
    }
    if (dominantMonth >= 0) {
      labels[0] = `${dominantMonth}月`
      lastMonth = dominantMonth
    }
    for (let weekIndex = 1; weekIndex < weeks.length; weekIndex += 1) {
      const firstDay = weeks[weekIndex]?.find((day) => !day.future)
      if (!firstDay) continue
      const month = Number(firstDay.date.slice(5, 7))
      if (!Number.isFinite(month) || month === lastMonth) continue
      labels[weekIndex] = `${month}月`
      lastMonth = month
    }
    return labels
  }, [weeks])

  // Quantile cutoffs keep the scale informative even when a single day dominates.
  const thresholds = useMemo(() => {
    const values = days
      .filter((day) => !day.future)
      .map((day) => metricValue(day, metric))
      .filter((value) => value > 0)
      .sort((a, b) => a - b)
    if (values.length === 0) return [0, 0, 0] as const
    const at = (quantile: number) =>
      values[Math.min(values.length - 1, Math.floor(quantile * values.length))] ?? 0
    return [at(0.3), at(0.65), at(0.9)] as const
  }, [days, metric])

  const stats = useMemo(() => {
    let activeDays = 0
    let peak: UsageHeatmapDay | null = null
    for (const day of days) {
      if (day.future || day.requests <= 0) continue
      activeDays += 1
      if (!peak || metricValue(day, metric) > metricValue(peak, metric)) peak = day
    }
    return { activeDays, peak }
  }, [days, metric])

  const levelFor = (value: number): number => {
    if (value <= 0) return 0
    if (value <= thresholds[0]) return 1
    if (value <= thresholds[1]) return 2
    if (value <= thresholds[2]) return 3
    return 4
  }

  const showTip = (day: UsageHeatmapDay, event: ReactPointerEvent<HTMLSpanElement>) => {
    const body = bodyRef.current
    if (!body) return
    const rect = body.getBoundingClientRect()
    const localX = event.clientX - rect.left
    const localY = event.clientY - rect.top
    setTip({
      day,
      x: clamp(localX, 94, Math.max(94, rect.width - 94)),
      y: Math.max(106, localY),
    })
  }

  const heatLabel =
    metric === 'tokens'
      ? '最近 53 周每日 Token 消耗热力图'
      : '最近 53 周每日请求数热力图'

  return (
    <section className={styles.card} aria-labelledby={titleId}>
      <div className={styles.head}>
        <div className={styles.heading}>
          <div className={styles.titleRow}>
            <h2 id={titleId} className={styles.title}>
              用量热力图
            </h2>
            <span className={styles.periodTag}>最近 53 周</span>
          </div>
          <p className={styles.sub}>每日用量密度一览；热力图固定展示过去一年，不随顶部时间范围变化</p>
        </div>
        <div className={styles.tabs} role="tablist" aria-label="热力图指标">
          {METRICS.map((item) => {
            const active = metric === item.id
            return (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={active}
                className={active ? `${styles.tab} ${styles.tabActive}` : styles.tab}
                onClick={() => {
                  setMetric(item.id)
                  setTip(null)
                }}
              >
                {item.label}
              </button>
            )
          })}
        </div>
      </div>

      {days.length === 0 ? (
        <div className={styles.empty}>暂无热力图数据</div>
      ) : (
        <div className={styles.body} data-metric={metric} ref={bodyRef}>
          <div
            className={styles.monthsRow}
            style={{ gridTemplateColumns: `repeat(${weeks.length}, minmax(0, 1fr))` }}
          >
            {monthLabels.map((label, weekIndex) =>
              label ? (
                <span
                  key={`${label}-${weekIndex}`}
                  className={styles.monthLabel}
                  style={{ gridColumnStart: weekIndex + 1 }}
                >
                  {label}
                </span>
              ) : null,
            )}
          </div>

          <div className={styles.gridRow}>
            <div className={styles.weekdays} aria-hidden="true">
              {WEEKDAYS.map((label, index) => (
                <span key={index}>{label}</span>
              ))}
            </div>
            <div
              className={styles.grid}
              style={{ gridTemplateColumns: `repeat(${weeks.length}, minmax(0, 1fr))` }}
              role="img"
              aria-label={`${heatLabel}，活跃 ${formatInteger(stats.activeDays)} 天`}
            >
              {weeks.map((week, weekIndex) => (
                <div key={weekIndex} className={styles.week}>
                  {week.map((day) => {
                    const level = day.future ? 0 : levelFor(metricValue(day, metric))
                    return (
                      <span
                        key={day.date}
                        className={styles.cell}
                        data-level={level}
                        data-future={day.future ? 'true' : undefined}
                        style={
                          level > 0 ? { animationDelay: `${Math.min(weekIndex, 52) * 5}ms` } : undefined
                        }
                        onPointerEnter={(event) => {
                          if (!day.future) showTip(day, event)
                        }}
                        onPointerMove={(event) => {
                          if (!day.future) showTip(day, event)
                        }}
                        onPointerLeave={() => setTip(null)}
                      />
                    )
                  })}
                </div>
              ))}
            </div>
          </div>

          <div className={styles.foot}>
            <span className={styles.footMeta}>
              活跃 {formatInteger(stats.activeDays)} 天
              {stats.peak ? (
                <>
                  {' '}
                  · 峰值{' '}
                  {metric === 'tokens'
                    ? `${formatCompact(stats.peak.totalTokens)} Token`
                    : `${formatInteger(stats.peak.requests)} 次`}
                  （{shortDate(stats.peak.date)}）
                </>
              ) : (
                ' · 暂无用量记录'
              )}
            </span>
            <span className={styles.legend} aria-hidden="true">
              <span>少</span>
              {[0, 1, 2, 3, 4].map((level) => (
                <i key={level} className={styles.legendCell} data-level={level} />
              ))}
              <span>多</span>
            </span>
          </div>

          {tip ? (
            <div className={styles.tooltip} style={{ left: tip.x, top: tip.y }}>
              <span className={styles.tipDate}>{formatDateKey(tip.day.date)}</span>
              <div className={styles.tipValue}>
                <strong>
                  {metric === 'tokens'
                    ? formatCompact(tip.day.totalTokens)
                    : formatInteger(tip.day.requests)}
                </strong>
                <em>{metric === 'tokens' ? 'Token' : '次请求'}</em>
              </div>
              <p>
                {formatInteger(tip.day.requests)} 次请求 · {formatCompact(tip.day.totalTokens)} Token
              </p>
            </div>
          ) : null}
        </div>
      )}
    </section>
  )
}