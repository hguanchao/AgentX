import { useCallback, useEffect, useState } from 'react'
import { Copy, Eye, EyeOff, KeyRound, Pencil, Plus, Trash2 } from 'lucide-react'
import {
  deleteGatewayKey,
  fetchGatewayKeySecret,
  fetchGatewayKeys,
  updateGatewayKey,
  type GatewayKey,
  type PublicProvider,
} from '@/api/client'
import { GatewayKeyDialog } from '@/components/GatewayKeyDialog'
import { Button, ConfirmDialog, Switch, useToast } from '@/ui'
import { copyText } from '@/utils/clipboard'
import { errorText } from '@/utils/errors'
import { formatTime } from '@/utils/format'
import styles from './GatewayKeysCard.module.css'

interface GatewayKeysCardProps {
  providers: PublicProvider[]
}

export function GatewayKeysCard({ providers }: GatewayKeysCardProps) {
  const [keys, setKeys] = useState<GatewayKey[]>([])
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [dialogOpen, setDialogOpen] = useState(false)
  const [editing, setEditing] = useState<GatewayKey | null>(null)
  const [deleting, setDeleting] = useState<GatewayKey | null>(null)
  const [revealedId, setRevealedId] = useState<string | null>(null)
  const [revealedSecret, setRevealedSecret] = useState<string | null>(null)
  const { showToast } = useToast()

  const loadKeys = useCallback(
    async (reportError: boolean) => {
      try {
        const list = await fetchGatewayKeys()
        setKeys(list)
      } catch (err) {
        if (reportError) showToast('error', `读取网关密钥失败：${errorText(err)}`)
      } finally {
        setLoading(false)
      }
    },
    [showToast],
  )

  useEffect(() => {
    void loadKeys(true)
  }, [loadKeys])

  const openCreate = () => {
    setEditing(null)
    setDialogOpen(true)
  }

  const openEdit = (key: GatewayKey) => {
    setEditing(key)
    setDialogOpen(true)
  }

  const handleSaved = async () => {
    setRevealedId(null)
    setRevealedSecret(null)
    await loadKeys(false)
  }

  const resolveSecret = async (key: GatewayKey): Promise<string | null> => {
    if (revealedId === key.id && revealedSecret) return revealedSecret
    try {
      const { key: secret } = await fetchGatewayKeySecret(key.id)
      setRevealedId(key.id)
      setRevealedSecret(secret)
      return secret
    } catch (err) {
      showToast('error', `读取密钥失败：${errorText(err)}`)
      return null
    }
  }

  const handleToggleReveal = async (key: GatewayKey) => {
    if (revealedId === key.id) {
      setRevealedId(null)
      setRevealedSecret(null)
      return
    }
    await resolveSecret(key)
  }

  const handleCopy = async (key: GatewayKey) => {
    const secret = await resolveSecret(key)
    if (!secret) return
    const ok = await copyText(secret)
    if (ok) {
      showToast('success', `密钥「${key.name}」已复制`)
    } else {
      showToast('error', '复制密钥失败：无法写入剪贴板')
    }
  }

  const handleToggle = async (key: GatewayKey) => {
    setBusyId(key.id)
    try {
      const updated = await updateGatewayKey(key.id, { enabled: !key.enabled })
      setKeys((prev) => prev.map((item) => (item.id === updated.id ? updated : item)))
      showToast('success', `网关密钥「${updated.name}」已${updated.enabled ? '启用' : '停用'}`)
    } catch (err) {
      showToast('error', `${key.enabled ? '停用' : '启用'}网关密钥失败：${errorText(err)}`)
    } finally {
      setBusyId(null)
    }
  }

  const handleDelete = async () => {
    const target = deleting
    if (!target) return
    setDeleting(null)
    setBusyId(target.id)
    try {
      await deleteGatewayKey(target.id)
      setKeys((prev) => prev.filter((item) => item.id !== target.id))
      if (revealedId === target.id) {
        setRevealedId(null)
        setRevealedSecret(null)
      }
      showToast('success', `网关密钥「${target.name}」已删除`)
    } catch (err) {
      showToast('error', `删除网关密钥失败：${errorText(err)}`)
    } finally {
      setBusyId(null)
    }
  }

  const isExpired = (key: GatewayKey) =>
    key.expired || (key.expiresAtMs !== null && key.expiresAtMs <= Date.now())

  const scopeSummary = (key: GatewayKey) => {
    if (key.allowedModels.length === 0) return '全部模型'
    if (key.allowedModels.length <= 4) return key.allowedModels.join('、')
    return `${key.allowedModels.slice(0, 4).join('、')} 等 ${key.allowedModels.length} 项`
  }

  return (
    <section className={styles.card} aria-labelledby="gateway-keys-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="gateway-keys-title" className={styles.cardTitle}>
            网关密钥
            {keys.length > 0 ? <span className={styles.countBadge}>{keys.length}</span> : null}
          </h2>
          <p className={styles.cardSub}>
            为其他工具或调用方分配独立的 API Key，可限制可用模型与有效期；用量按密钥名称区分。
          </p>
        </div>
        <Button type="button" variant="secondary" size="sm" onClick={openCreate}>
          <Plus size={14} strokeWidth={2} aria-hidden="true" />
          新建密钥
        </Button>
      </div>

      <div className={styles.cardBody}>
        {loading ? (
          <p className={styles.placeholder}>正在读取网关密钥…</p>
        ) : keys.length === 0 ? (
          <div className={styles.empty}>
            <span className={styles.emptyIcon} aria-hidden="true">
              <KeyRound size={16} strokeWidth={1.8} />
            </span>
            <p>还没有命名密钥，客户端当前使用上方的主 API Key。</p>
          </div>
        ) : (
          <div className={styles.keyList}>
            {keys.map((key) => {
              const expired = isExpired(key)
              const revealed = revealedId === key.id && revealedSecret !== null
              const state = expired ? 'expired' : key.enabled ? 'on' : 'off'
              return (
                <article key={key.id} className={styles.keyRow} data-disabled={!key.enabled ? 'true' : undefined}>
                  <div className={styles.keyMain}>
                    <div className={styles.keyTitleRow}>
                      <strong className={styles.keyName}>{key.name}</strong>
                      <span className={styles.statusTag} data-state={state}>
                        {expired ? '已过期' : key.enabled ? '已启用' : '已停用'}
                      </span>
                      <code className={styles.keyValue} title={key.keyPreview}>
                        {revealed ? revealedSecret : key.keyPreview}
                      </code>
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        iconOnly
                        aria-label={revealed ? '隐藏密钥' : '显示密钥'}
                        title={revealed ? '隐藏密钥' : '显示密钥'}
                        onClick={() => void handleToggleReveal(key)}
                      >
                        {revealed ? (
                          <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                        ) : (
                          <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                        )}
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        iconOnly
                        aria-label="复制密钥"
                        title="复制密钥"
                        onClick={() => void handleCopy(key)}
                      >
                        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
                      </Button>
                    </div>
                    <div className={styles.keyMetaRow}>
                      <span className={styles.metaItem} title={key.allowedModels.join('\n') || '全部模型'}>
                        模型范围：{scopeSummary(key)}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className={styles.metaItem}>
                        {key.expiresAtMs === null
                          ? '长期有效'
                          : expired
                            ? `已于 ${formatTime(key.expiresAtMs)} 过期`
                            : `${formatTime(key.expiresAtMs)} 到期`}
                      </span>
                    </div>
                  </div>
                  <div className={styles.keyActions}>
                    <Switch
                      checked={key.enabled}
                      onChange={() => void handleToggle(key)}
                      label={`启用网关密钥 ${key.name}`}
                      disabled={busyId === key.id}
                    />
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      onClick={() => openEdit(key)}
                      disabled={busyId === key.id}
                    >
                      <Pencil size={13} strokeWidth={1.8} aria-hidden="true" />
                      编辑
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      iconOnly
                      aria-label={`删除网关密钥 ${key.name}`}
                      title="删除"
                      onClick={() => setDeleting(key)}
                      disabled={busyId === key.id}
                    >
                      <Trash2 size={15} strokeWidth={1.7} aria-hidden="true" />
                    </Button>
                  </div>
                </article>
              )
            })}
          </div>
        )}
      </div>

      <GatewayKeyDialog
        open={dialogOpen}
        keyData={editing}
        providers={providers}
        onClose={() => setDialogOpen(false)}
        onSaved={handleSaved}
      />

      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open) setDeleting(null)
        }}
        title="删除网关密钥"
        description={
          deleting
            ? `删除网关密钥「${deleting.name}」后，使用该密钥的客户端将立即无法访问网关，且不可恢复。`
            : ''
        }
        confirmLabel="删除密钥"
        onConfirm={() => void handleDelete()}
        onCancel={() => setDeleting(null)}
      />
    </section>
  )
}
