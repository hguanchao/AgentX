import { useCallback, useEffect, useState } from 'react'
import { CheckCircle2, RefreshCw, Stethoscope, TriangleAlert } from 'lucide-react'
import { fetchDoctorReport, type DoctorReport } from '@/api/client'
import { Button } from '@/ui'
import { errorText } from '@/utils/errors'
import { formatTime } from '@/utils/format'
import styles from './DoctorCard.module.css'

export function DoctorCard() {
  const [report, setReport] = useState<DoctorReport | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    setLoading(true)
    try {
      const next = await fetchDoctorReport()
      setReport(next)
      setError(null)
    } catch (err) {
      setError(`运行体检失败：${errorText(err)}`)
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <section className={styles.card} aria-labelledby="doctor-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="doctor-title" className={styles.cardTitle}>
            <Stethoscope size={16} strokeWidth={1.8} aria-hidden="true" />
            运行体检
            {report ? (
              <span
                className={styles.statusBadge}
                data-tone={report.status === 'ok' ? 'ok' : 'warn'}
              >
                {report.status === 'ok' ? '通过' : `${report.warnings.length} 项提醒`}
              </span>
            ) : null}
          </h2>
          <p className={styles.cardSub}>
            只读检查供应商、路由组、网关密钥、智能体接入与安全防护配置
            {report ? ` · 检查于 ${formatTime(report.checkedAtMs)}` : ''}。
          </p>
        </div>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={loading}
          onClick={() => void load()}
        >
          <RefreshCw size={13} strokeWidth={1.8} aria-hidden="true" />
          {loading ? '检查中…' : '重新体检'}
        </Button>
      </div>

      <div className={styles.cardBody}>
        {error ? <p className={styles.error}>{error}</p> : null}
        {!report && loading ? <p className={styles.placeholder}>正在检查当前配置…</p> : null}
        {report ? (
          <>
            <div className={styles.metrics}>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>网关</span>
                <strong data-tone={report.gateway.running ? 'ok' : 'warn'}>
                  {report.gateway.running ? '运行中' : '未运行'}
                </strong>
                <span className={styles.metricSub}>
                  {report.gateway.bind}:{report.gateway.port}
                </span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>供应商</span>
                <strong>
                  {report.providers.enabled}
                  <em> / {report.providers.total}</em>
                </strong>
                <span className={styles.metricSub}>已启用</span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>可用模型</span>
                <strong>{report.providers.models}</strong>
                <span className={styles.metricSub}>含路由组与插件</span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>路由组</span>
                <strong>
                  {report.routeGroups.enabled}
                  <em> / {report.routeGroups.total}</em>
                </strong>
                <span className={styles.metricSub}>已启用</span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>网关密钥</span>
                <strong data-tone={report.gatewayKeys.expired > 0 ? 'warn' : undefined}>
                  {report.gatewayKeys.total}
                </strong>
                <span className={styles.metricSub}>
                  {report.gatewayKeys.expired > 0
                    ? `${report.gatewayKeys.expired} 个过期`
                    : '无过期'}
                </span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>已接入智能体</span>
                <strong>
                  {report.agents.connected}
                  <em> / {report.agents.total}</em>
                </strong>
                <span className={styles.metricSub}>已连接</span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>临时下架模型</span>
                <strong data-tone={report.delistedModels.count > 0 ? 'warn' : undefined}>
                  {report.delistedModels.count}
                </strong>
                <span className={styles.metricSub}>
                  {report.delistedModels.count > 0 ? '24 小时后自动恢复' : '无'}
                </span>
              </div>
              <div className={styles.metric}>
                <span className={styles.metricLabel}>安全防护</span>
                <strong data-tone={report.security.enabled ? 'ok' : 'warn'}>
                  {report.security.enabled ? '已开启' : '未开启'}
                </strong>
                <span className={styles.metricSub}>出站脱敏</span>
              </div>
            </div>

            {report.warnings.length > 0 ? (
              <ul className={styles.warnings}>
                {report.warnings.map((warning) => (
                  <li key={warning} className={styles.warningItem}>
                    <TriangleAlert size={14} strokeWidth={1.8} aria-hidden="true" />
                    <span>{warning}</span>
                  </li>
                ))}
              </ul>
            ) : (
              <p className={styles.okLine}>
                <CheckCircle2 size={14} strokeWidth={1.8} aria-hidden="true" />
                各项检查通过，未发现问题。
              </p>
            )}
          </>
        ) : null}
      </div>
    </section>
  )
}
