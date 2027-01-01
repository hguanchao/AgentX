import { useEffect, useState } from 'react'
import { ShieldCheck, TriangleAlert, X } from 'lucide-react'
import * as Dialog from '@radix-ui/react-dialog'
import { fetchUsageRequestDetail, type UsageRecord, type UsageRequestDiagnostics } from '@/api/client'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import { errorText } from '@/utils/errors'
import { formatInteger, formatShare } from '@/utils/usage'
import {
  formatCost,
  formatRequestDateTime,
  formatRequestDuration,
  formatRequestSpeed,
  requestCacheHitRate,
  type RequestCostInfo,
  type RequestProviderMeta,
} from '@/utils/usageRequest'
import styles from './UsageRequestDetailDialog.module.css'

interface UsageRequestDetailDialogProps {
  record: UsageRecord | null
  meta: RequestProviderMeta | null
  cost: RequestCostInfo | null
  onClose: () => void
}

export function UsageRequestDetailDialog({
  record,
  meta,
  cost,
  onClose,
}: UsageRequestDetailDialogProps) {
  const [diagnostics, setDiagnostics] = useState<UsageRequestDiagnostics | null>(null)
  const [diagLoading, setDiagLoading] = useState(false)
  const [diagError, setDiagError] = useState<string | null>(null)
  const [diagTab, setDiagTab] = useState<
    'requestHeaders' | 'upstreamHeaders' | 'requestBody' | 'responseHeaders' | 'responseBody'
  >(record?.error ? 'responseBody' : 'requestHeaders')

  const requestId = record?.requestId
  const failed = Boolean(record?.error)
  useEffect(() => {
    setDiagnostics(null)
    setDiagError(null)
    setDiagTab(failed ? 'responseBody' : 'requestHeaders')
    if (!requestId) {
      setDiagLoading(false)
      return
    }
    let cancelled = false
    setDiagLoading(true)
    fetchUsageRequestDetail(requestId)
      .then((result) => {
        if (!cancelled) setDiagnostics(result.detail)
      })
      .catch((err) => {
        if (!cancelled) setDiagError(errorText(err))
      })
      .finally(() => {
        if (!cancelled) setDiagLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [requestId, failed])

  if (!record) return null
  const success = record.status >= 200 && record.status < 300
  const normalInput = Math.max(
    0,
    record.promptTokens - record.cacheReadTokens - record.cacheWriteTokens,
  )
  const cacheHitRate = requestCacheHitRate(record)
  const firstTokenText =
    record.firstTokenMs != null
      ? formatRequestDuration(record.firstTokenMs)
      : record.stream
        ? '未记录'
        : '—'
  const protocolText = meta?.protocol ? PROTOCOL_LABELS[meta.protocol] : '未知'
  const providerName = meta?.name ?? record.providerId
  const accent = meta?.accent ?? 'var(--txt-3)'
  const priceText = cost
    ? `输入 ${cost.priceInput != null ? `$${cost.priceInput} / 1M` : '未配置'} · 输出 ${
        cost.priceOutput != null ? `$${cost.priceOutput} / 1M` : '未配置'
      }`
    : '未配置模型价格'
  const inputBreakdownTotal = normalInput + record.cacheReadTokens + record.cacheWriteTokens
  const share = (value: number) =>
    inputBreakdownTotal > 0 ? `${(value / inputBreakdownTotal) * 100}%` : '0%'
  const security = record.security
  const diagTabs = [
    {
      id: 'requestHeaders' as const,
      label: '请求头',
      count: diagnostics?.inboundHeaders.length ?? 0,
    },
    {
      id: 'upstreamHeaders' as const,
      label: '上游请求头',
      count: diagnostics?.upstreamHeaders.length ?? 0,
    },
    { id: 'requestBody' as const, label: '请求体' },
    {
      id: 'responseHeaders' as const,
      label: '响应头',
      count: diagnostics?.responseHeaders.length ?? 0,
    },
    { id: 'responseBody' as const, label: '响应体' },
  ]
  const activeHeaders =
    diagTab === 'requestHeaders'
      ? diagnostics?.inboundHeaders
      : diagTab === 'upstreamHeaders'
        ? diagnostics?.upstreamHeaders
        : diagTab === 'responseHeaders'
          ? diagnostics?.responseHeaders
          : null
  const bodyText =
    diagTab === 'requestBody'
      ? diagnostics?.requestBody
      : diagTab === 'responseBody'
        ? diagnostics?.responseBody
        : null
  const bodyTruncated =
    diagTab === 'requestBody'
      ? diagnostics?.requestBodyTruncated
      : diagTab === 'responseBody'
        ? diagnostics?.responseBodyTruncated
        : false
  const responseError = diagTab === 'responseBody' && failed
  const displayedBody =
    diagTab === 'responseBody' && !bodyText && record.error ? record.error : bodyText

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className={styles.backdrop} />
        <Dialog.Content className={styles.modal} aria-describedby={undefined}>
          <header className={styles.head}>
            <div className={styles.headMain}>
              <div className={styles.headTitleRow}>
                <Dialog.Title className={styles.title}>请求详情</Dialog.Title>
                <span className={`${styles.statusChip} ${success ? styles.ok : styles.fail}`}>
                  <i aria-hidden="true" />
                  {success ? '成功' : '失败'} ·{' '}
                  {record.status > 0 ? `HTTP ${record.status}` : '无响应'}
                </span>
              </div>
              <p className={styles.subtitle}>
                {formatRequestDateTime(record.timestampMs)} · {record.model || '未知模型'}
              </p>
            </div>
            <Dialog.Close asChild>
              <button type="button" className={styles.closeBtn} aria-label="关闭">
                <X size={17} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </Dialog.Close>
          </header>

          <div className={styles.body}>
            <section className={styles.overview}>
              <div className={styles.routeRow}>
                <div className={styles.providerIdentity}>
                  <span
                    className={styles.providerMark}
                    style={{
                      color: accent,
                      background: `color-mix(in srgb, ${accent} 14%, transparent)`,
                      borderColor: `color-mix(in srgb, ${accent} 28%, transparent)`,
                    }}
                    aria-hidden="true"
                  >
                    {providerName.slice(0, 1).toUpperCase()}
                  </span>
                  <div className={styles.providerText}>
                    <div className={styles.providerName} title={providerName}>
                      {providerName}
                      {meta?.removed ? <span className={styles.removed}>已删除</span> : null}
                    </div>
                    <div className={styles.providerMeta}>
                      <span>{protocolText}</span>
                      <span className={styles.metaDivider} aria-hidden="true">
                        ·
                      </span>
                      <span>{record.stream ? '流式' : '非流式'}</span>
                    </div>
                  </div>
                </div>

                <div className={styles.modelRoute}>
                  <div className={styles.modelItem}>
                    <span className={styles.modelLabel}>请求模型</span>
                    <code title={record.model}>{record.model || '—'}</code>
                  </div>
                  <span className={styles.modelArrow} aria-hidden="true">
                    →
                  </span>
                  <div className={styles.modelItem}>
                    <span className={styles.modelLabel}>实际模型</span>
                    <code title={record.upstreamModel}>{record.upstreamModel || '—'}</code>
                  </div>
                </div>
              </div>

              <div className={styles.kpiGrid}>
                <div className={styles.kpi}>
                  <span className={styles.kpiLabel}>总耗时</span>
                  <strong className={styles.kpiValue}>
                    {formatRequestDuration(record.durationMs)}
                  </strong>
                </div>
                <div className={styles.kpi}>
                  <span className={styles.kpiLabel}>首字耗时</span>
                  <strong className={styles.kpiValue}>{firstTokenText}</strong>
                  <span className={styles.kpiHint}>
                    {record.stream ? '仅流式请求统计' : '非流式请求'}
                  </span>
                </div>
                <div className={styles.kpi}>
                  <span className={styles.kpiLabel}>输出速度</span>
                  <strong className={styles.kpiValue}>
                    {formatRequestSpeed(record.completionTokens, record.durationMs)}
                  </strong>
                  <span className={styles.kpiHint}>输出 Token / 总耗时</span>
                </div>
                <div className={styles.kpi}>
                  <span className={styles.kpiLabel}>费用（估算）</span>
                  <strong className={styles.kpiValue}>
                    {cost ? formatCost(cost.value) : '—'}
                  </strong>
                  <span className={styles.kpiHint}>
                    {cost ? '按当前模型配置估算' : '未配置模型价格'}
                  </span>
                </div>
              </div>

              <div className={styles.pricingRow}>
                <span>计价方式</span>
                <div className={styles.pricingValue}>
                  <span>{priceText}</span>
                  {cost ? <em>实际以账单为准</em> : null}
                </div>
              </div>
            </section>

            <section className={styles.card}>
              <div className={styles.cardHead}>
                <h3 className={styles.cardTitle}>Token 用量</h3>
                <span className={styles.cachePill}>
                  缓存命中率 {cacheHitRate == null ? '—' : formatShare(cacheHitRate)}
                </span>
              </div>
              <div className={styles.tokenStats}>
                <div className={styles.tokenStat}>
                  <span>输入（含缓存）</span>
                  <strong>{formatInteger(record.promptTokens)}</strong>
                </div>
                <div className={styles.tokenStat}>
                  <span>输出</span>
                  <strong>{formatInteger(record.completionTokens)}</strong>
                </div>
                <div className={styles.tokenStat}>
                  <span>总计</span>
                  <strong>{formatInteger(record.totalTokens)}</strong>
                </div>
              </div>
              <div
                className={styles.breakdownBar}
                role="img"
                aria-label="输入 Token 构成"
              >
                {normalInput > 0 ? (
                  <i
                    className={styles.segNormal}
                    style={{ width: share(normalInput) }}
                    aria-hidden="true"
                  />
                ) : null}
                {record.cacheReadTokens > 0 ? (
                  <i
                    className={styles.segRead}
                    style={{ width: share(record.cacheReadTokens) }}
                    aria-hidden="true"
                  />
                ) : null}
                {record.cacheWriteTokens > 0 ? (
                  <i
                    className={styles.segWrite}
                    style={{ width: share(record.cacheWriteTokens) }}
                    aria-hidden="true"
                  />
                ) : null}
              </div>
              <div className={styles.legend}>
                <span>
                  <i className={styles.swNormal} aria-hidden="true" />
                  普通输入 <strong>{formatInteger(normalInput)}</strong>
                </span>
                <span>
                  <i className={styles.swRead} aria-hidden="true" />
                  缓存读取 <strong>{formatInteger(record.cacheReadTokens)}</strong>
                </span>
                <span>
                  <i className={styles.swWrite} aria-hidden="true" />
                  缓存写入 <strong>{formatInteger(record.cacheWriteTokens)}</strong>
                </span>
              </div>
            </section>

            <section className={styles.card}>
              <h3 className={styles.cardTitle}>请求信息</h3>
              <dl className={styles.infoGrid}>
                <div className={styles.infoItem}>
                  <dt>Agent</dt>
                  <dd className={record.agent ? styles.infoStrong : styles.infoMuted}>
                    {record.agent ?? '未识别'}
                  </dd>
                </div>
                <div className={styles.infoItem}>
                  <dt>时间</dt>
                  <dd>{formatRequestDateTime(record.timestampMs)}</dd>
                </div>
                <div className={styles.infoItem}>
                  <dt>供应商</dt>
                  <dd title={providerName}>
                    {providerName}
                    {meta?.removed ? '（已删除）' : ''}
                  </dd>
                </div>
                <div className={styles.infoItem}>
                  <dt>账号</dt>
                  <dd
                    className={record.account ? undefined : styles.infoMuted}
                    title={record.account ?? undefined}
                  >
                    {record.account ?? '未记录'}
                  </dd>
                </div>
                <div className={styles.infoItem}>
                  <dt>协议</dt>
                  <dd>{protocolText}</dd>
                </div>
                <div className={styles.infoItem}>
                  <dt>供应商 ID</dt>
                  <dd className={styles.mono}>{record.providerId}</dd>
                </div>
              </dl>
            </section>

            <section className={styles.card}>
              <div className={styles.cardHead}>
                <h3 className={styles.cardTitle}>排查信息</h3>
                <span className={styles.diagHint}>仅保存在本机 · 保留最近 300 条</span>
              </div>
              {!record.requestId ? (
                <>
                  {record.error ? (
                    <div className={`${styles.diagPanel} ${styles.diagPanelError}`}>
                      <pre className={`${styles.diagCode} ${styles.diagCodeError}`}>
                        {record.error}
                      </pre>
                    </div>
                  ) : null}
                  <p className={styles.diagEmpty}>该请求为旧记录，没有请求头等其他排查信息。</p>
                </>
              ) : diagLoading ? (
                <p className={styles.diagEmpty}>正在读取排查信息…</p>
              ) : diagError ? (
                <p className={styles.diagError}>读取排查信息失败：{diagError}</p>
              ) : !diagnostics ? (
                <>
                  {record.error ? (
                    <div className={`${styles.diagPanel} ${styles.diagPanelError}`}>
                      <pre className={`${styles.diagCode} ${styles.diagCodeError}`}>
                        {record.error}
                      </pre>
                    </div>
                  ) : null}
                  <p className={styles.diagEmpty}>
                    其余排查信息已过期或被清理（仅保留最近 300 条请求）。
                  </p>
                </>
              ) : (
                <>
                  <div className={styles.diagUrlRow}>
                    <span className={styles.diagMethod}>{diagnostics.method || 'POST'}</span>
                    <code title={diagnostics.upstreamUrl}>
                      {diagnostics.upstreamUrl || '—'}
                    </code>
                  </div>
                  <div className={styles.diagTabs} role="tablist" aria-label="排查信息分类">
                    {diagTabs.map((tab) => (
                      <button
                        key={tab.id}
                        type="button"
                        role="tab"
                        aria-selected={diagTab === tab.id}
                        className={
                          diagTab === tab.id
                            ? `${styles.diagTab} ${styles.diagTabActive}`
                            : styles.diagTab
                        }
                        onClick={() => setDiagTab(tab.id)}
                      >
                        {tab.label}
                        {tab.count != null ? (
                          <span className={styles.diagTabCount}>{tab.count}</span>
                        ) : null}
                      </button>
                    ))}
                  </div>
                  <div
                    className={
                      responseError
                        ? `${styles.diagPanel} ${styles.diagPanelError}`
                        : styles.diagPanel
                    }
                  >
                    {activeHeaders ? (
                      activeHeaders.length > 0 ? (
                        <div className={styles.diagHeaders}>
                          {activeHeaders.map((header, index) => (
                            <div
                              key={`${header.name}-${index}`}
                              className={styles.diagHeaderRow}
                            >
                              <span className={styles.diagHeaderName}>{header.name}</span>
                              <span className={styles.diagHeaderValue}>{header.value}</span>
                            </div>
                          ))}
                        </div>
                      ) : (
                        <p className={styles.diagEmpty}>无</p>
                      )
                    ) : (
                      <>
                        <div className={styles.diagBodyMeta}>
                          <span>
                            {diagTab === 'requestBody'
                              ? '发送到上游的请求体'
                              : diagnostics.stream
                                ? '流式响应预览（原始 SSE）'
                                : '上游响应体'}
                          </span>
                          <span className={styles.diagBodyMetaEnd}>
                            {responseError ? (
                              <span className={styles.diagErrorTag}>
                                <TriangleAlert size={11} strokeWidth={2} aria-hidden="true" />
                                请求失败
                              </span>
                            ) : null}
                            {bodyTruncated ? (
                              <span className={styles.diagTruncated}>仅显示前 8KB</span>
                            ) : null}
                          </span>
                        </div>
                        <pre
                          className={
                            responseError
                              ? `${styles.diagCode} ${styles.diagCodeError}`
                              : styles.diagCode
                          }
                        >
                          {displayedBody || '（空）'}
                        </pre>
                      </>
                    )}
                  </div>
                </>
              )}
            </section>

            {security &&
            (security.masked > 0 || security.warned > 0 || security.blocked > 0) ? (
              <section className={styles.card}>
                <div className={styles.cardHead}>
                  <h3 className={styles.cardTitle}>安全防护</h3>
                  <ShieldCheck size={14} strokeWidth={1.9} aria-hidden="true" />
                </div>
                <div className={styles.securityStats}>
                  <div>
                    <span>脱敏</span>
                    <strong>{formatInteger(security.masked)}</strong>
                  </div>
                  <div>
                    <span>提醒</span>
                    <strong>{formatInteger(security.warned)}</strong>
                  </div>
                  <div>
                    <span>拦截</span>
                    <strong>{formatInteger(security.blocked)}</strong>
                  </div>
                </div>
                {security.hits && security.hits.length > 0 ? (
                  <div className={styles.hitList}>
                    {security.hits.map((hit) => (
                      <span
                        key={`${hit.kind}-${hit.action}`}
                        className={styles.hitChip}
                      >
                        {hit.kind}
                        <em>× {hit.count}</em>
                        <small>{hit.action}</small>
                      </span>
                    ))}
                  </div>
                ) : null}
              </section>
            ) : null}

          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
