import { ShieldCheck, X } from 'lucide-react'
import * as Dialog from '@radix-ui/react-dialog'
import type { UsageRecord } from '@/api/client'
import { PROTOCOL_LABELS } from '@/constants/protocols'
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
  const priceText = cost
    ? `输入 ${cost.priceInput != null ? `$${cost.priceInput} / 1M` : '未配置'} · 输出 ${
        cost.priceOutput != null ? `$${cost.priceOutput} / 1M` : '未配置'
      }`
    : null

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
          <div className={styles.head}>
            <div className={styles.heading}>
              <Dialog.Title className={styles.title}>请求详情</Dialog.Title>
              <p className={styles.subtitle}>
                {formatRequestDateTime(record.timestampMs)} · {record.model}
              </p>
            </div>
            <Dialog.Close asChild>
              <button type="button" className={styles.closeBtn} aria-label="关闭">
                <X size={16} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </Dialog.Close>
          </div>

          <div className={styles.body}>
            <div className={styles.summaryBar}>
              <span className={`${styles.statusChip} ${success ? styles.ok : styles.fail}`}>
                <i aria-hidden="true" />
                {success ? '成功' : '失败'} · {record.status > 0 ? `HTTP ${record.status}` : '无响应'}
              </span>
              <span className={styles.tag}>{record.stream ? '流式' : '非流式'}</span>
              <span className={styles.tag}>
                {meta?.name ?? record.providerId}
                {meta?.removed ? '（已删除）' : ''}
              </span>
              {meta ? (
                <span className={styles.tag}>
                  <i
                    className={styles.dot}
                    style={{ background: meta.accent }}
                    aria-hidden="true"
                  />
                  {protocolText}
                </span>
              ) : null}
              {record.security &&
              (record.security.masked > 0 ||
                record.security.warned > 0 ||
                record.security.blocked > 0) ? (
                <span className={styles.tag}>
                  <ShieldCheck size={11} strokeWidth={2} aria-hidden="true" />
                  安全防护 · 脱敏 {record.security.masked} · 提醒 {record.security.warned} · 拦截{' '}
                  {record.security.blocked}
                </span>
              ) : null}
            </div>

            <section className={styles.section}>
              <h3 className={styles.sectionTitle}>请求信息</h3>
              <dl className={styles.rows}>
                <div className={styles.row}>
                  <dt>时间</dt>
                  <dd>{formatRequestDateTime(record.timestampMs)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>Agent</dt>
                  <dd>{record.agent ?? '未识别'}</dd>
                </div>
                <div className={styles.row}>
                  <dt>供应商</dt>
                  <dd>{meta?.name ?? record.providerId}</dd>
                </div>
                <div className={styles.row}>
                  <dt>账号</dt>
                  <dd>{record.account ?? '未记录'}</dd>
                </div>
                <div className={styles.row}>
                  <dt>协议</dt>
                  <dd>{protocolText}</dd>
                </div>
                <div className={styles.row}>
                  <dt>请求模型</dt>
                  <dd className={styles.mono}>{record.model || '—'}</dd>
                </div>
                <div className={styles.row}>
                  <dt>实际模型</dt>
                  <dd className={styles.mono}>{record.upstreamModel || '—'}</dd>
                </div>
                <div className={styles.row}>
                  <dt>供应商 ID</dt>
                  <dd className={styles.mono}>{record.providerId}</dd>
                </div>
              </dl>
            </section>

            <section className={styles.section}>
              <h3 className={styles.sectionTitle}>耗时与速度</h3>
              <dl className={styles.rows}>
                <div className={styles.row}>
                  <dt>总耗时</dt>
                  <dd>{formatRequestDuration(record.durationMs)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>首字耗时</dt>
                  <dd>{firstTokenText}</dd>
                </div>
                <div className={styles.row}>
                  <dt>输出速度</dt>
                  <dd>
                    {formatRequestSpeed(record.completionTokens, record.durationMs)}
                    <span className={styles.rowHint}>按输出 Token / 总耗时估算</span>
                  </dd>
                </div>
              </dl>
            </section>

            <section className={styles.section}>
              <h3 className={styles.sectionTitle}>Token</h3>
              <dl className={styles.rows}>
                <div className={styles.row}>
                  <dt>输入（含缓存）</dt>
                  <dd>{formatInteger(record.promptTokens)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>普通输入</dt>
                  <dd>{formatInteger(normalInput)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>缓存读取</dt>
                  <dd>{formatInteger(record.cacheReadTokens)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>缓存写入</dt>
                  <dd>{formatInteger(record.cacheWriteTokens)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>输出</dt>
                  <dd>{formatInteger(record.completionTokens)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>总计</dt>
                  <dd>{formatInteger(record.totalTokens)}</dd>
                </div>
                <div className={styles.row}>
                  <dt>缓存命中率</dt>
                  <dd>{cacheHitRate == null ? '—' : formatShare(cacheHitRate)}</dd>
                </div>
              </dl>
            </section>

            <section className={styles.section}>
              <h3 className={styles.sectionTitle}>费用</h3>
              <dl className={styles.rows}>
                <div className={styles.row}>
                  <dt>费用（估算）</dt>
                  <dd>{cost ? formatCost(cost.value) : '—'}</dd>
                </div>
                <div className={styles.row}>
                  <dt>计价方式</dt>
                  <dd>
                    {priceText ?? '未配置模型价格'}
                    {priceText ? (
                      <span className={styles.rowHint}>按当前模型配置估算，实际以账单为准</span>
                    ) : null}
                  </dd>
                </div>
              </dl>
            </section>

            {record.security && (record.security.hits?.length ?? 0) > 0 ? (
              <section className={styles.section}>
                <h3 className={styles.sectionTitle}>安全防护</h3>
                <dl className={styles.rows}>
                  <div className={styles.row}>
                    <dt>脱敏</dt>
                    <dd>{formatInteger(record.security.masked)} 处</dd>
                  </div>
                  <div className={styles.row}>
                    <dt>提醒</dt>
                    <dd>{formatInteger(record.security.warned)} 处</dd>
                  </div>
                  <div className={styles.row}>
                    <dt>拦截</dt>
                    <dd>{formatInteger(record.security.blocked)} 处</dd>
                  </div>
                  <div className={styles.row}>
                    <dt>命中类型</dt>
                    <dd>
                      {(record.security.hits ?? [])
                        .map((hit) => `${hit.kind} × ${hit.count}（${hit.action}）`)
                        .join('、')}
                    </dd>
                  </div>
                </dl>
              </section>
            ) : null}

            {record.error ? (
              <section className={styles.errorBlock}>
                <h3 className={styles.errorTitle}>错误信息</h3>
                <p className={styles.errorText}>{record.error}</p>
              </section>
            ) : null}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
