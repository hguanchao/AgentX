import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { ChevronDown, ChevronUp, Plus, Route, X } from 'lucide-react'
import {
  createRouteGroup,
  updateRouteGroup,
  type PublicProvider,
  type RouteGroup,
  type RouteGroupStrategy,
} from '@/api/client'
import {
  Button,
  Dialog,
  DialogBody,
  DialogFooter,
  DialogHeader,
  DialogIcon,
  Input,
  Select,
  useToast,
} from '@/ui'
import { errorText } from '@/utils/errors'
import { slugProviderId } from '@/utils/providerId'
import styles from './RouteGroupDialog.module.css'

const ID_MAX_LENGTH = 64

const STRATEGY_HINTS: Record<RouteGroupStrategy, string> = {
  order: '按候选顺序依次尝试，首个候选失败或额度耗尽时自动切换到下一个。',
  roundRobin: '每次请求从下一个候选开始轮询，成功即返回，失败时继续尝试后续候选。',
}

function deriveRouteGroupId(name: string, existingIds: Iterable<string>): string {
  const taken = new Set(existingIds)
  const slug = slugProviderId(name) || 'group'
  const bounded = (value: string) => value.slice(0, ID_MAX_LENGTH).replace(/[-._]+$/g, '')
  const base = bounded(slug) || 'group'
  if (!taken.has(base)) return base
  for (let suffix = 2; suffix < 10_000; suffix += 1) {
    const tail = `-${suffix}`
    const candidate = `${base.slice(0, ID_MAX_LENGTH - tail.length).replace(/[-._]+$/g, '')}${tail}`
    if (!taken.has(candidate)) return candidate
  }
  return 'group'
}

function candidateModels(provider: PublicProvider | undefined): Array<{ value: string; label: string; description?: string }> {
  if (!provider) return []
  const seen = new Set<string>()
  const out: Array<{ value: string; label: string; description?: string }> = []
  const push = (model: string) => {
    const value = model.trim()
    if (!value || seen.has(value)) return
    seen.add(value)
    const mapped = provider.modelMap[value]
    out.push({
      value,
      label: value,
      description: mapped && mapped !== value ? `→ ${mapped}` : undefined,
    })
  }
  provider.modelNames.forEach(push)
  Object.keys(provider.modelMap).forEach(push)
  provider.availableModels.forEach(push)
  return out
}

interface RouteGroupDialogProps {
  open: boolean
  /** 为空表示新建。 */
  group: RouteGroup | null
  providers: PublicProvider[]
  existingIds: string[]
  onClose: () => void
  onSaved: () => Promise<void> | void
}

export function RouteGroupDialog({
  open,
  group,
  providers,
  existingIds,
  onClose,
  onSaved,
}: RouteGroupDialogProps) {
  const [name, setName] = useState('')
  const [id, setId] = useState('')
  const [idTouched, setIdTouched] = useState(false)
  const [strategy, setStrategy] = useState<RouteGroupStrategy>('order')
  const [candidates, setCandidates] = useState<string[]>([])
  const [pickProviderId, setPickProviderId] = useState('')
  const [pickModel, setPickModel] = useState('')
  const [saving, setSaving] = useState(false)
  const nameInputRef = useRef<HTMLInputElement>(null)
  const { showToast } = useToast()

  useEffect(() => {
    if (!open) return
    setName(group?.name ?? '')
    setId(group?.id ?? '')
    setIdTouched(Boolean(group))
    setStrategy(group?.strategy ?? 'order')
    setCandidates(group?.candidates ?? [])
    setPickProviderId(providers[0]?.id ?? '')
    setPickModel('')
    setSaving(false)
    // 仅在打开弹窗或切换编辑对象时重置草稿。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, group])

  const pickProvider = providers.find((provider) => provider.id === pickProviderId)
  const modelOptions = useMemo(() => candidateModels(pickProvider), [pickProvider])

  useEffect(() => {
    if (!open) return
    const first = providers[0]
    if (!pickProvider && first) {
      setPickProviderId(first.id)
    }
  }, [open, pickProvider, providers])

  useEffect(() => {
    if (!modelOptions.some((option) => option.value === pickModel)) {
      setPickModel(modelOptions[0]?.value ?? '')
    }
  }, [modelOptions, pickModel])

  const providerOptions = providers.map((provider) => ({
    value: provider.id,
    label: provider.enabled ? provider.name : `${provider.name}（已停用）`,
  }))

  const nextCandidate = pickProvider && pickModel ? `${pickProvider.id}/${pickModel}` : ''
  const duplicateCandidate = nextCandidate !== '' && candidates.includes(nextCandidate)

  const handleNameChange = (value: string) => {
    setName(value)
    if (!group && !idTouched) {
      setId(deriveRouteGroupId(value, existingIds))
    }
  }

  const addCandidate = () => {
    if (!nextCandidate || duplicateCandidate) return
    setCandidates((prev) => [...prev, nextCandidate])
  }

  const moveCandidate = (index: number, offset: -1 | 1) => {
    setCandidates((prev) => {
      const target = index + offset
      if (target < 0 || target >= prev.length) return prev
      const item = prev[index]
      if (item === undefined) return prev
      const next = [...prev]
      next.splice(index, 1)
      next.splice(target, 0, item)
      return next
    })
  }

  const removeCandidate = (index: number) => {
    setCandidates((prev) => prev.filter((_, position) => position !== index))
  }

  const providerName = (providerId: string) =>
    providers.find((provider) => provider.id === providerId)?.name ?? providerId

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const trimmedName = name.trim()
    if (!trimmedName) {
      showToast('error', '路由组名称不能为空')
      return
    }
    const groupId = (group?.id ?? id).trim()
    if (!group && !/^[a-z0-9][a-z0-9._-]{0,63}$/.test(groupId)) {
      showToast('error', '路由组 ID 仅支持小写字母、数字、点、下划线和连字符')
      return
    }
    if (candidates.length === 0) {
      showToast('error', '路由组至少需要一个模型候选')
      return
    }
    setSaving(true)
    try {
      if (group) {
        await updateRouteGroup(group.id, {
          name: trimmedName,
          enabled: group.enabled,
          strategy,
          candidates,
        })
        showToast('success', `路由组「${trimmedName}」已保存`)
      } else {
        const created = await createRouteGroup({
          id: groupId,
          name: trimmedName,
          enabled: true,
          strategy,
          candidates,
        })
        showToast('success', `路由组「${created.name}」已创建`)
      }
      await onSaved()
      onClose()
    } catch (err) {
      showToast('error', `${group ? '保存' : '创建'}路由组失败：${errorText(err)}`)
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !saving) onClose()
      }}
      size="md"
      onOpenAutoFocus={(event) => {
        event.preventDefault()
        nameInputRef.current?.focus()
      }}
    >
      <DialogHeader
        title={group ? '编辑路由组' : '新建路由组'}
        subtitle={group ? `group/${group.id}` : '把多个模型候选组合成一个虚拟模型'}
        leading={
          <DialogIcon>
            <Route size={18} strokeWidth={1.8} />
          </DialogIcon>
        }
      />
      <form className={styles.form} onSubmit={(event) => void handleSubmit(event)}>
        <DialogBody className={styles.body}>
          <div className={styles.row}>
            <label className={styles.field}>
              <span className={styles.label}>名称</span>
              <Input
                ref={nameInputRef}
                size="md"
                value={name}
                onChange={(event) => handleNameChange(event.target.value)}
                placeholder="例如：主力编码模型"
                aria-label="路由组名称"
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <label className={styles.field}>
              <span className={styles.label}>ID</span>
              <Input
                size="md"
                mono
                value={id}
                onChange={(event) => {
                  setIdTouched(true)
                  setId(event.target.value)
                }}
                disabled={Boolean(group)}
                placeholder="自动生成，可修改"
                aria-label="路由组 ID"
                spellCheck={false}
                autoComplete="off"
              />
            </label>
          </div>
          <p className={styles.hint}>
            客户端调用时使用的虚拟模型 ID：<code>group/{id.trim() || '…'}</code>
            {group ? '；ID 保存后不可修改。' : '；仅支持小写字母、数字、点、下划线和连字符。'}
          </p>

          <div className={styles.field}>
            <span className={styles.label}>策略</span>
            <Select
              value={strategy}
              onChange={(value) => setStrategy(value as RouteGroupStrategy)}
              label="路由组策略"
              size="md"
              width="full"
              options={[
                { value: 'order', label: '顺序回退' },
                { value: 'roundRobin', label: '轮询' },
              ]}
            />
            <p className={styles.hint}>{STRATEGY_HINTS[strategy]}</p>
          </div>

          <div className={styles.field}>
            <span className={styles.label}>候选模型</span>
            {candidates.length === 0 ? (
              <p className={styles.empty}>还没有候选，从下方选择供应商和模型后添加。</p>
            ) : (
              <ol className={styles.candidates}>
                {candidates.map((candidate, index) => {
                  const slash = candidate.indexOf('/')
                  const providerId = slash >= 0 ? candidate.slice(0, slash) : candidate
                  const modelPart = slash >= 0 ? candidate.slice(slash + 1) : candidate
                  return (
                    <li key={candidate} className={styles.candidateRow}>
                      <span className={styles.candidateIndex}>{index + 1}</span>
                      <span className={styles.candidateName}>
                        <strong>{providerName(providerId)}</strong>
                        <code>{modelPart}</code>
                      </span>
                      <span className={styles.candidateActions}>
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          iconOnly
                          aria-label="上移候选"
                          title="上移"
                          disabled={index === 0}
                          onClick={() => moveCandidate(index, -1)}
                        >
                          <ChevronUp size={14} strokeWidth={1.8} aria-hidden="true" />
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          iconOnly
                          aria-label="下移候选"
                          title="下移"
                          disabled={index === candidates.length - 1}
                          onClick={() => moveCandidate(index, 1)}
                        >
                          <ChevronDown size={14} strokeWidth={1.8} aria-hidden="true" />
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          iconOnly
                          aria-label="移除候选"
                          title="移除"
                          onClick={() => removeCandidate(index)}
                        >
                          <X size={14} strokeWidth={1.8} aria-hidden="true" />
                        </Button>
                      </span>
                    </li>
                  )
                })}
              </ol>
            )}
          </div>

          <div className={styles.picker}>
            <div className={styles.pickerField}>
              <span className={styles.pickerLabel}>供应商</span>
              <Select
                value={pickProviderId}
                onChange={(value) => {
                  setPickProviderId(value)
                  setPickModel('')
                }}
                label="候选供应商"
                size="md"
                width="full"
                placeholder="选择供应商"
                options={providerOptions}
                disabled={providers.length === 0}
              />
            </div>
            <div className={styles.pickerField}>
              <span className={styles.pickerLabel}>模型</span>
              <Select
                value={pickModel}
                onChange={setPickModel}
                label="候选模型"
                size="md"
                width="full"
                placeholder={modelOptions.length ? '选择模型' : '暂无模型'}
                options={modelOptions}
                disabled={modelOptions.length === 0}
              />
            </div>
            <Button
              type="button"
              variant="secondary"
              size="md"
              onClick={addCandidate}
              disabled={!nextCandidate || duplicateCandidate}
              title={duplicateCandidate ? '该候选已在列表中' : undefined}
            >
              <Plus size={14} strokeWidth={2} aria-hidden="true" />
              添加
            </Button>
          </div>
          {providers.length === 0 ? (
            <p className={styles.hint}>请先在「供应商」页添加并启用至少一个供应商。</p>
          ) : null}
        </DialogBody>
        <DialogFooter>
          <Button type="button" variant="secondary" size="md" onClick={onClose} disabled={saving}>
            取消
          </Button>
          <Button type="submit" variant="primary" size="md" disabled={saving}>
            {saving ? '保存中…' : group ? '保存修改' : '创建路由组'}
          </Button>
        </DialogFooter>
      </form>
    </Dialog>
  )
}
