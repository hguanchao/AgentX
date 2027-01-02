import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { Bookmark, Play, RefreshCw, Save, Trash2 } from 'lucide-react'
import {
  applyAgentProfile,
  createAgentProfile,
  deleteAgentProfile,
  fetchAgentProfiles,
  type AgentProfile,
  type AgentProfileDrift,
} from '@/api/client'
import {
  Button,
  ConfirmDialog,
  Dialog,
  DialogBody,
  DialogFooter,
  DialogHeader,
  DialogIcon,
  Input,
  useToast,
} from '@/ui'
import { errorText } from '@/utils/errors'
import styles from './AgentProfilesCard.module.css'

function driftDetail(item: AgentProfileDrift): string {
  switch (item.state) {
    case 'model_changed':
      return `${item.agentName} 当前使用 ${item.actualModel ?? '未知模型'}，方案为 ${item.expectedModel}`
    case 'disconnected':
      return `${item.agentName} 当前未接入`
    case 'missing':
      return `${item.agentName} 未检测到`
    default:
      return ''
  }
}

interface AgentProfilesCardProps {
  /** 应用方案写入本机 Agent 配置后通知页面刷新。 */
  onChanged?: () => void
}

export function AgentProfilesCard({ onChanged }: AgentProfilesCardProps) {
  const { showToast } = useToast()
  const [profiles, setProfiles] = useState<AgentProfile[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [dialogOpen, setDialogOpen] = useState(false)
  const [name, setName] = useState('')
  const [saving, setSaving] = useState(false)
  const [applyingId, setApplyingId] = useState<string | null>(null)
  const [deleting, setDeleting] = useState<AgentProfile | null>(null)
  const nameInputRef = useRef<HTMLInputElement>(null)

  const load = useCallback(async () => {
    try {
      setProfiles(await fetchAgentProfiles())
      setError(null)
    } catch (err) {
      setError(`读取配置方案失败：${errorText(err)}`)
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const openDialog = () => {
    setName('')
    setSaving(false)
    setDialogOpen(true)
  }

  const handleCreate = async (event: FormEvent) => {
    event.preventDefault()
    const trimmed = name.trim()
    if (!trimmed) {
      showToast('error', '保存配置方案失败：方案名称不能为空')
      return
    }
    setSaving(true)
    try {
      await createAgentProfile(trimmed)
      showToast('success', `配置方案「${trimmed}」已保存`)
      setDialogOpen(false)
      await load()
    } catch (err) {
      showToast('error', `保存配置方案失败：${errorText(err)}`)
    } finally {
      setSaving(false)
    }
  }

  const handleApply = async (profile: AgentProfile) => {
    setApplyingId(profile.id)
    try {
      const result = await applyAgentProfile(profile.id)
      if (result.failed === 0) {
        showToast('success', `配置方案「${profile.name}」已应用，${result.applied} 个 Agent 已更新`)
      } else {
        const firstError = result.results.find((item) => !item.ok)?.error
        showToast(
          'error',
          `应用配置方案失败：${result.failed} 个 Agent 未更新${firstError ? `，${firstError}` : ''}`,
        )
      }
      await load()
      onChanged?.()
    } catch (err) {
      showToast('error', `应用配置方案失败：${errorText(err)}`)
    } finally {
      setApplyingId(null)
    }
  }

  const handleDelete = async () => {
    const target = deleting
    if (!target) return
    try {
      await deleteAgentProfile(target.id)
      showToast('success', `配置方案「${target.name}」已删除`)
      setDeleting(null)
      await load()
    } catch (err) {
      showToast('error', `删除配置方案失败：${errorText(err)}`)
    }
  }

  return (
    <section className={styles.card} aria-labelledby="agent-profiles-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="agent-profiles-title" className={styles.cardTitle}>
            <Bookmark size={15} strokeWidth={1.8} aria-hidden="true" />
            配置方案
            {profiles.length > 0 ? (
              <span className={styles.countBadge}>{profiles.length}</span>
            ) : null}
          </h2>
          <p className={styles.cardSub}>
            保存已接入 Agent 的模型选择，一键应用到本机并检测当前配置与方案的差异。
          </p>
        </div>
        <div className={styles.headActions}>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            iconOnly
            aria-label="刷新配置方案"
            title="刷新"
            disabled={loading}
            onClick={() => void load()}
          >
            <RefreshCw size={14} strokeWidth={1.8} aria-hidden="true" />
          </Button>
          <Button type="button" variant="secondary" size="sm" onClick={openDialog}>
            <Save size={13} strokeWidth={1.8} aria-hidden="true" />
            保存当前方案
          </Button>
        </div>
      </div>

      <div className={styles.cardBody}>
        {loading ? (
          <p className={styles.placeholder}>正在读取配置方案…</p>
        ) : error ? (
          <p className={styles.error}>{error}</p>
        ) : profiles.length === 0 ? (
          <p className={styles.placeholder}>
            还没有配置方案。接入 Agent 并选择模型后，点击「保存当前方案」记录当前选择。
          </p>
        ) : (
          <ul className={styles.list}>
            {profiles.map((profile) => {
              const applying = applyingId === profile.id
              const driftItems = profile.drift.filter((item) => item.state !== 'matched')
              return (
                <li key={profile.id} className={styles.row}>
                  <div className={styles.rowMain}>
                    <div className={styles.rowTitle}>
                      <strong className={styles.profileName}>{profile.name}</strong>
                      <span
                        className={styles.driftBadge}
                        data-tone={profile.inSync ? 'ok' : 'warn'}
                      >
                        {profile.inSync ? '已同步' : `${profile.drifted} 项漂移`}
                      </span>
                    </div>
                    <p className={styles.entries}>
                      {profile.entries
                        .map((entry) => `${entry.agentName || entry.agentId} → ${entry.model}`)
                        .join(' · ')}
                    </p>
                    {driftItems.length > 0 ? (
                      <ul className={styles.driftList}>
                        {driftItems.map((item) => (
                          <li key={item.agentId} className={styles.driftItem}>
                            {driftDetail(item)}
                          </li>
                        ))}
                      </ul>
                    ) : null}
                  </div>
                  <div className={styles.rowActions}>
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      disabled={applyingId !== null || deleting !== null}
                      onClick={() => void handleApply(profile)}
                    >
                      <Play size={13} strokeWidth={1.8} aria-hidden="true" />
                      {applying ? '应用中…' : '应用方案'}
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      iconOnly
                      aria-label={`删除配置方案 ${profile.name}`}
                      title="删除方案"
                      disabled={applyingId !== null}
                      onClick={() => setDeleting(profile)}
                    >
                      <Trash2 size={14} strokeWidth={1.8} aria-hidden="true" />
                    </Button>
                  </div>
                </li>
              )
            })}
          </ul>
        )}
      </div>

      <Dialog
        open={dialogOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !saving) setDialogOpen(false)
        }}
        size="sm"
        onOpenAutoFocus={(event) => {
          event.preventDefault()
          nameInputRef.current?.focus()
        }}
      >
        <DialogHeader
          title="保存当前配置方案"
          subtitle="记录当前已接入 Agent 的模型选择"
          leading={
            <DialogIcon>
              <Bookmark size={18} strokeWidth={1.8} />
            </DialogIcon>
          }
        />
        <form onSubmit={(event) => void handleCreate(event)}>
          <DialogBody className={styles.dialogBody}>
            <label className={styles.field}>
              <span className={styles.label}>方案名称</span>
              <Input
                ref={nameInputRef}
                size="md"
                value={name}
                onChange={(event) => setName(event.target.value)}
                placeholder="例如：日常编码 / 深度思考"
                aria-label="配置方案名称"
                maxLength={48}
                spellCheck={false}
                autoComplete="off"
              />
              <p className={styles.hint}>方案保存后可在列表中一键应用或删除。</p>
            </label>
          </DialogBody>
          <DialogFooter>
            <Button
              type="button"
              variant="secondary"
              size="md"
              disabled={saving}
              onClick={() => setDialogOpen(false)}
            >
              取消
            </Button>
            <Button type="submit" variant="primary" size="md" disabled={saving}>
              {saving ? '保存中…' : '保存方案'}
            </Button>
          </DialogFooter>
        </form>
      </Dialog>

      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open) setDeleting(null)
        }}
        title="删除配置方案"
        description={
          deleting
            ? `删除配置方案「${deleting.name}」后不可恢复，已接入的 Agent 配置不会受到影响。`
            : ''
        }
        confirmLabel="删除方案"
        onConfirm={() => void handleDelete()}
        onCancel={() => setDeleting(null)}
      />
    </section>
  )
}
