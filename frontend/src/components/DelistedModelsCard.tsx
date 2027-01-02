import { useCallback, useEffect, useState } from 'react'
import { CircleSlash2, RefreshCw, RotateCcw } from 'lucide-react'
import {
  fetchDelistedModels,
  restoreDelistedModel,
  type DelistedModel,
} from '@/api/client'
import { Button, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import { formatTime } from '@/utils/format'
import styles from './DelistedModelsCard.module.css'

export function DelistedModelsCard() {
  const { showToast } = useToast()
  const [models, setModels] = useState<DelistedModel[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [restoring, setRestoring] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setModels(await fetchDelistedModels())
      setError(null)
    } catch (err) {
      setError(`读取临时下架模型失败：${errorText(err)}`)
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const handleRestore = async (model: DelistedModel) => {
    const key = `${model.providerId}\u0000${model.upstreamModel}`
    setRestoring(key)
    try {
      await restoreDelistedModel(model.providerId, model.upstreamModel)
      showToast('success', `模型「${model.upstreamModel}」已恢复，后续请求可重新路由到该模型`)
      await load()
    } catch (err) {
      showToast('error', `恢复模型失败：${errorText(err)}`)
    } finally {
      setRestoring(null)
    }
  }

  return (
    <section className={styles.card} aria-labelledby="delisted-models-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="delisted-models-title" className={styles.cardTitle}>
            <CircleSlash2 size={16} strokeWidth={1.8} aria-hidden="true" />
            临时下架模型
            {models.length > 0 ? (
              <span className={styles.countBadge}>{models.length}</span>
            ) : null}
          </h2>
          <p className={styles.cardSub}>
            上游提示模型不存在或已废弃后，该模型会从选路与模型目录中临时移除，24 小时后自动恢复，也可手动恢复。
          </p>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          iconOnly
          aria-label="刷新临时下架模型"
          title="刷新"
          disabled={loading}
          onClick={() => void load()}
        >
          <RefreshCw size={14} strokeWidth={1.8} aria-hidden="true" />
        </Button>
      </div>
      <div className={styles.cardBody}>
        {loading ? (
          <p className={styles.placeholder}>正在读取临时下架记录…</p>
        ) : error ? (
          <p className={styles.error}>{error}</p>
        ) : models.length === 0 ? (
          <p className={styles.placeholder}>当前没有被临时下架的模型。</p>
        ) : (
          <ul className={styles.list}>
            {models.map((model) => {
              const key = `${model.providerId}\u0000${model.upstreamModel}`
              const busy = restoring === key
              return (
                <li key={key} className={styles.row}>
                  <div className={styles.rowMain}>
                    <div className={styles.rowTitle}>
                      <strong className={styles.providerName}>{model.providerName}</strong>
                      <code className={styles.model} title={model.upstreamModel}>
                        {model.upstreamModel}
                      </code>
                      {model.status ? (
                        <span className={styles.statusPill}>HTTP {model.status}</span>
                      ) : null}
                    </div>
                    {model.reason ? (
                      <p className={styles.reason} title={model.reason}>
                        {model.reason}
                      </p>
                    ) : null}
                    <p className={styles.meta}>
                      发现于 {formatTime(model.detectedAtMs)} · 预计 {formatTime(model.expiresAtMs)}{' '}
                      自动恢复
                    </p>
                  </div>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    disabled={busy}
                    onClick={() => void handleRestore(model)}
                  >
                    <RotateCcw size={13} strokeWidth={1.8} aria-hidden="true" />
                    {busy ? '恢复中…' : '恢复'}
                  </Button>
                </li>
              )
            })}
          </ul>
        )}
      </div>
    </section>
  )
}
