import { useCallback, useEffect, useMemo, useState } from 'react'
import { Pencil, Plus, Route, Trash2 } from 'lucide-react'
import {
  deleteRouteGroup,
  fetchRouteGroups,
  updateRouteGroup,
  type PublicProvider,
  type RouteGroup,
  type RouteGroupStrategy,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { RouteGroupDialog } from '@/components/RouteGroupDialog'
import { Button, ConfirmDialog, Switch, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import styles from './RouteGroupsView.module.css'

const STRATEGY_LABELS: Record<RouteGroupStrategy, string> = {
  order: '顺序回退',
  roundRobin: '轮询',
}

interface RouteGroupsViewProps {
  providers: PublicProvider[]
  onChanged?: () => Promise<void> | void
}

export function RouteGroupsView({ providers, onChanged }: RouteGroupsViewProps) {
  const [groups, setGroups] = useState<RouteGroup[]>([])
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [dialogOpen, setDialogOpen] = useState(false)
  const [editing, setEditing] = useState<RouteGroup | null>(null)
  const [deleting, setDeleting] = useState<RouteGroup | null>(null)
  const { showToast } = useToast()

  const loadGroups = useCallback(async (reportError: boolean) => {
    try {
      const list = await fetchRouteGroups()
      setGroups(list)
    } catch (err) {
      if (reportError) showToast('error', `读取路由组失败：${errorText(err)}`)
    } finally {
      setLoading(false)
    }
  }, [showToast])

  useEffect(() => {
    void loadGroups(true)
  }, [loadGroups])

  const enabledCount = useMemo(() => groups.filter((group) => group.enabled).length, [groups])
  const existingIds = useMemo(() => groups.map((group) => group.id), [groups])

  const openCreate = () => {
    setEditing(null)
    setDialogOpen(true)
  }

  const openEdit = (group: RouteGroup) => {
    setEditing(group)
    setDialogOpen(true)
  }

  const handleSaved = async () => {
    await loadGroups(false)
    await onChanged?.()
  }

  const handleToggle = async (group: RouteGroup) => {
    setBusyId(group.id)
    try {
      const updated = await updateRouteGroup(group.id, {
        name: group.name,
        enabled: !group.enabled,
        strategy: group.strategy,
        candidates: group.candidates,
      })
      setGroups((prev) => prev.map((item) => (item.id === updated.id ? updated : item)))
      showToast('success', `路由组「${updated.name}」已${updated.enabled ? '启用' : '停用'}`)
      await onChanged?.()
    } catch (err) {
      showToast('error', `${group.enabled ? '停用' : '启用'}路由组失败：${errorText(err)}`)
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
      await deleteRouteGroup(target.id)
      setGroups((prev) => prev.filter((item) => item.id !== target.id))
      showToast('success', `路由组「${target.name}」已删除`)
      await onChanged?.()
    } catch (err) {
      showToast('error', `删除路由组失败：${errorText(err)}`)
    } finally {
      setBusyId(null)
    }
  }

  const providerName = (providerId: string) =>
    providers.find((provider) => provider.id === providerId)?.name ?? providerId

  return (
    <div className={`anim ${styles.page}`}>
      {loading ? (
        <div className={styles.loadingBox}>正在读取路由组…</div>
      ) : groups.length === 0 ? (
        <div className={styles.emptyList}>
          <span className={styles.emptyIcon} aria-hidden="true">
            <Route size={18} strokeWidth={1.7} />
          </span>
          <div className={styles.emptyText}>
            <strong>还没有路由组</strong>
            <span>
              将多个供应商的模型组合成一个虚拟模型（group/&lt;ID&gt;），候选失败或额度耗尽时自动切换。
            </span>
          </div>
          <Button type="button" variant="secondary" size="md" onClick={openCreate}>
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            新建路由组
          </Button>
        </div>
      ) : (
        <>
          <div className={styles.toolbar}>
            <div className={styles.summary}>
              共 {groups.length} 个路由组 · {enabledCount} 个已启用
            </div>
            <Button type="button" variant="primary" size="md" onClick={openCreate}>
              <Plus size={15} strokeWidth={2.1} aria-hidden="true" />
              新建路由组
            </Button>
          </div>

          <div className={styles.listPanel}>
            {groups.map((group) => (
              <article
                key={group.id}
                className={styles.groupCard}
                data-disabled={group.enabled ? undefined : 'true'}
              >
                <div className={styles.groupMain}>
                  <span className={styles.groupIcon} aria-hidden="true">
                    <Route size={17} strokeWidth={1.8} />
                  </span>
                  <div className={styles.groupInfo}>
                    <div className={styles.titleRow}>
                      <strong className={styles.groupName}>{group.name}</strong>
                      <span className={styles.statusTag} data-state={group.enabled ? 'on' : 'off'}>
                        {group.enabled ? '已启用' : '已停用'}
                      </span>
                      <code className={styles.modelId}>{group.modelId}</code>
                      <CopyButton value={group.modelId} label="复制模型 ID" />
                    </div>
                    <div className={styles.metaRow}>
                      <span>{STRATEGY_LABELS[group.strategy]}</span>
                      <span aria-hidden="true">·</span>
                      <span>{group.candidates.length} 个候选</span>
                    </div>
                    <ol className={styles.candidateList}>
                      {group.candidates.map((candidate, index) => {
                        const slash = candidate.indexOf('/')
                        const providerId = slash >= 0 ? candidate.slice(0, slash) : candidate
                        const modelPart = slash >= 0 ? candidate.slice(slash + 1) : candidate
                        return (
                          <li key={candidate} className={styles.candidateChip}>
                            <span className={styles.candidateIndex}>{index + 1}</span>
                            <span>{providerName(providerId)}</span>
                            <code>{modelPart}</code>
                          </li>
                        )
                      })}
                    </ol>
                  </div>
                </div>
                <div className={styles.groupActions}>
                  <Switch
                    checked={group.enabled}
                    onChange={() => void handleToggle(group)}
                    label={`启用路由组 ${group.name}`}
                    disabled={busyId === group.id}
                  />
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    onClick={() => openEdit(group)}
                    disabled={busyId === group.id}
                  >
                    <Pencil size={13} strokeWidth={1.8} aria-hidden="true" />
                    编辑
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    iconOnly
                    aria-label={`删除路由组 ${group.name}`}
                    title="删除"
                    onClick={() => setDeleting(group)}
                    disabled={busyId === group.id}
                  >
                    <Trash2 size={15} strokeWidth={1.7} aria-hidden="true" />
                  </Button>
                </div>
              </article>
            ))}
          </div>
        </>
      )}

      <RouteGroupDialog
        open={dialogOpen}
        group={editing}
        providers={providers}
        existingIds={existingIds}
        onClose={() => setDialogOpen(false)}
        onSaved={handleSaved}
      />

      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open) setDeleting(null)
        }}
        title="删除路由组"
        description={
          deleting
            ? `删除路由组「${deleting.name}」后，调用 ${deleting.modelId} 的客户端将无法使用该模型，且不可恢复。`
            : ''
        }
        confirmLabel="删除路由组"
        onConfirm={() => void handleDelete()}
        onCancel={() => setDeleting(null)}
      />
    </div>
  )
}
