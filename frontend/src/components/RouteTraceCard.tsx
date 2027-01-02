import { useCallback, useEffect, useState } from 'react'
import { ArrowRight, RefreshCw, Route } from 'lucide-react'
import { fetchRouteTraces, type RouteTrace } from '@/api/client'
import { Button } from '@/ui'
import { errorText } from '@/utils/errors'
import { formatTime } from '@/utils/format'
import styles from './RouteTraceCard.module.css'

const MAX_VISIBLE = 15

function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`
  return `${(ms / 1000).toFixed(1)} s`
}

interface RouteTraceCardProps {
  /** 用量汇总的请求数；变化时自动刷新最近路由记录。 */
  refreshKey?: number
}

export function RouteTraceCard({ refreshKey }: RouteTraceCardProps) {
  const [traces, setTraces] = useState<RouteTrace[]>([])
  const [loading, setLoading] = useState(true)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async (manual: boolean) => {
    if (manual) setRefreshing(true)
    try {
      const list = await fetchRouteTraces()
      setTraces(list)
      setError(null)
    } catch (err) {
      setError(`读取路由记录失败：${errorText(err)}`)
    } finally {
      setLoading(false)
      setRefreshing(false)
    }
  }, [])

  useEffect(() => {
    void load(false)
  }, [load, refreshKey])

  const visible = traces.slice(0, MAX_VISIBLE)

  return (
    <section className={styles.card} aria-labelledby="route-trace-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="route-trace-title" className={styles.cardTitle}>
            <Route size={16} strokeWidth={1.8} aria-hidden="true" />
            最近路由尝试
            {traces.length > 0 ? <span className={styles.countBadge}>{traces.length}</span> : null}
          </h2>
          <p className={styles.cardSub}>
            最近请求实际尝试过的供应商、上游模型与结果；用于排查回退、限流与供应商切换。
          </p>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          iconOnly
          aria-label="刷新路由记录"
          title="刷新"
          onClick={() => void load(true)}
          disabled={refreshing}
        >
          <RefreshCw size={14} strokeWidth={1.8} aria-hidden="true" />
        </Button>
      </div>
      <div className={styles.cardBody}>
        {loading ? (
          <p className={styles.placeholder}>正在读取路由记录…</p>
        ) : error ? (
          <p className={styles.error}>{error}</p>
        ) : visible.length === 0 ? (
          <p className={styles.placeholder}>
            还没有路由记录。发起一次对话请求后，这里会显示实际尝试过的供应商与结果。
          </p>
        ) : (
          <div className={styles.list}>
            {visible.map((trace) => (
              <article key={trace.id} className={styles.row}>
                <div className={styles.rowHead}>
                  <div className={styles.rowMain}>
                    <span className={styles.time}>{formatTime(trace.timestampMs)}</span>
                    <code className={styles.model} title={trace.requestedModel}>
                      {trace.requestedModel}
                    </code>
                    {trace.agent ? (
                      <span className={styles.agentTag}>{trace.agent}</span>
                    ) : null}
                    <span className={styles.protocolPill} title="入站协议">
                      {trace.inboundProtocol}
                    </span>
                    {trace.stream ? <span className={styles.streamTag}>流式</span> : null}
                  </div>
                  <div className={styles.rowStatus}>
                    <span
                      className={styles.statusChip}
                      data-tone={trace.ok ? 'ok' : 'fail'}
                      title={trace.error ?? trace.status?.toString() ?? ''}
                    >
                      {trace.ok ? '成功' : '失败'}
                      {trace.status ? ` ${trace.status}` : ''}
                    </span>
                    <span className={styles.duration}>{formatDuration(trace.totalMs)}</span>
                  </div>
                </div>
                {trace.attempts.length > 0 ? (
                  <div className={styles.attempts}>
                    {trace.attempts.map((attempt, index) => (
                      <span key={`${trace.id}-${index}`} className={styles.attemptWrap}>
                        {index > 0 ? (
                          <ArrowRight
                            size={12}
                            strokeWidth={1.8}
                            className={styles.arrow}
                            aria-hidden="true"
                          />
                        ) : null}
                        <span
                          className={styles.attempt}
                          data-ok={attempt.ok ? 'true' : 'false'}
                          title={`${attempt.providerId} · ${attempt.model} · ${attempt.protocol}${
                            attempt.error ? ` · ${attempt.error}` : ''
                          }`}
                        >
                          <strong>{attempt.providerName}</strong>
                          <code>{attempt.model}</code>
                          <span className={styles.attemptStatus}>
                            {attempt.status ?? 'ERR'}
                          </span>
                          <span className={styles.attemptLatency}>
                            {formatDuration(attempt.latencyMs)}
                          </span>
                        </span>
                      </span>
                    ))}
                  </div>
                ) : null}
                {!trace.ok && trace.error ? (
                  <p className={styles.errorText}>{trace.error}</p>
                ) : null}
              </article>
            ))}
            {traces.length > MAX_VISIBLE ? (
              <p className={styles.moreHint}>
                仅显示最近 {MAX_VISIBLE} 条，共保留 {traces.length} 条内存记录。
              </p>
            ) : null}
          </div>
        )}
      </div>
    </section>
  )
}
