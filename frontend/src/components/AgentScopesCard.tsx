import { useCallback, useEffect, useMemo, useState } from 'react'
import { Eye, RefreshCw } from 'lucide-react'
import {
  fetchAgentModelScopes,
  updateAgentModelScope,
  type AgentInfo,
  type AgentModelScopes,
} from '@/api/client'
import {
  Button,
  Dialog,
  DialogBody,
  DialogFooter,
  DialogHeader,
  DialogIcon,
  MultiSelect,
  useToast,
} from '@/ui'
import { errorText } from '@/utils/errors'
import styles from './AgentScopesCard.module.css'

interface AgentScopesCardProps {
  agents: AgentInfo[]
  /** 当前全部可用模型（供应商ID/模型ID 或插件模型 ID）。 */
  models: string[]
  onChanged?: () => void
}

export function AgentScopesCard({ agents, models, onChanged }: AgentScopesCardProps) {
  const { showToast } = useToast()
  const [scopes, setScopes] = useState<AgentModelScopes>({})
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [dialogAgent, setDialogAgent] = useState<AgentInfo | null>(null)
  const [picked, setPicked] = useState<string[]>([])
  const [saving, setSaving] = useState(false)

  const load = useCallback(async () => {
    try {
      setScopes(await fetchAgentModelScopes())
      setError(null)
    } catch (err) {
      setError(`读取可见模型设置失败：${errorText(err)}`)
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const rows = useMemo(
    () =>
      agents
        .filter((agent) => agent.detected || agent.connected || (scopes[agent.id]?.length ?? 0) > 0)
        .sort((a, b) => Number(b.connected) - Number(a.connected) || Number(b.detected) - Number(a.detected)),
    [agents, scopes],
  )

  const openDialog = (agent: AgentInfo) => {
    setDialogAgent(agent)
    setPicked(scopes[agent.id] ?? [])
    setSaving(false)
  }

  const options = useMemo(() => {
    const out: Array<{ value: string; label: string }> = []
    const seen = new Set<string>()
    const push = (value: string) => {
      if (!value || seen.has(value)) return
      seen.add(value)
      out.push({ value, label: value })
    }
    for (const model of models) push(model)
    for (const pattern of picked) push(pattern)
    return out
  }, [models, picked])

  const handleSave = async () => {
    if (!dialogAgent) return
    setSaving(true)
    try {
      const response = await updateAgentModelScope(dialogAgent.id, picked)
      if (response.warning) {
        showToast('error', response.warning)
      } else if (response.switchedModel) {
        showToast(
          'success',
          `已更新 ${dialogAgent.name} 可见模型，当前模型已切换为 ${response.switchedModel}`,
        )
      } else {
        showToast('success', `已更新 ${dialogAgent.name} 可见模型`)
      }
      setDialogAgent(null)
      await load()
      onChanged?.()
    } catch (err) {
      showToast('error', `更新可见模型失败：${errorText(err)}`)
    } finally {
      setSaving(false)
    }
  }

  return (
    <section className={styles.card} aria-labelledby="agent-scopes-title">
      <div className={styles.cardHead}>
        <div>
          <h2 id="agent-scopes-title" className={styles.cardTitle}>
            <Eye size={15} strokeWidth={1.8} aria-hidden="true" />
            Agent 可见模型
            {Object.keys(scopes).length > 0 ? (
              <span className={styles.countBadge}>{Object.keys(scopes).length}</span>
            ) : null}
          </h2>
          <p className={styles.cardSub}>
            按 Agent 限定各自可见的模型清单；未配置表示全部模型可见，已接入的 Agent 保存后立即同步。
          </p>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          iconOnly
          aria-label="刷新可见模型设置"
          title="刷新"
          disabled={loading}
          onClick={() => void load()}
        >
          <RefreshCw size={14} strokeWidth={1.8} aria-hidden="true" />
        </Button>
      </div>

      <div className={styles.cardBody}>
        {loading ? (
          <p className={styles.placeholder}>正在读取可见模型设置…</p>
        ) : error ? (
          <p className={styles.error}>{error}</p>
        ) : rows.length === 0 ? (
          <p className={styles.placeholder}>检测到本机 Agent 后可在这里限定各自可见的模型。</p>
        ) : (
          <ul className={styles.list}>
            {rows.map((agent) => {
              const scope = scopes[agent.id] ?? []
              return (
                <li key={agent.id} className={styles.row}>
                  <div className={styles.rowMain}>
                    <strong className={styles.agentName}>{agent.name}</strong>
                    {scope.length === 0 ? (
                      <span className={styles.scopeAll}>全部模型可见</span>
                    ) : (
                      <span className={styles.scopePatterns} title={scope.join('、')}>
                        {scope.map((pattern) => (
                          <code key={pattern} className={styles.pattern}>
                            {pattern}
                          </code>
                        ))}
                      </span>
                    )}
                  </div>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    onClick={() => openDialog(agent)}
                  >
                    配置
                  </Button>
                </li>
              )
            })}
          </ul>
        )}
      </div>

      <Dialog
        open={dialogAgent !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !saving) setDialogAgent(null)
        }}
        size="md"
      >
        <DialogHeader
          title={dialogAgent ? `配置 ${dialogAgent.name} 可见模型` : '配置可见模型'}
          subtitle="仅控制该 Agent 可选与可切换的模型，不影响网关整体模型目录"
          leading={
            <DialogIcon>
              <Eye size={18} strokeWidth={1.8} />
            </DialogIcon>
          }
        />
        <DialogBody className={styles.dialogBody}>
          <div className={styles.field}>
            <span className={styles.label}>可见模型</span>
            <MultiSelect
              label="可见模型"
              values={picked}
              onChange={setPicked}
              options={options}
              placeholder={picked.length ? `已选择 ${picked.length} 项` : '未选择表示全部模型可见'}
              emptyText="暂无可用模型，请先配置供应商"
              size="md"
              width="full"
            />
            <p className={styles.hint}>
              保存后立即重写该 Agent 的模型清单；若当前使用的模型不在新范围内，会自动切换到首个可见模型。
            </p>
          </div>
        </DialogBody>
        <DialogFooter>
          <Button
            type="button"
            variant="secondary"
            size="md"
            disabled={saving}
            onClick={() => setDialogAgent(null)}
          >
            取消
          </Button>
          <Button type="button" variant="primary" size="md" disabled={saving} onClick={() => void handleSave()}>
            {saving ? '保存中…' : '保存范围'}
          </Button>
        </DialogFooter>
      </Dialog>
    </section>
  )
}
