import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { KeyRound } from 'lucide-react'
import {
  createGatewayKey,
  fetchRouteGroups,
  updateGatewayKey,
  type PublicProvider,
  type GatewayKey,
  type RouteGroup,
} from '@/api/client'
import {
  Button,
  Dialog,
  DialogBody,
  DialogFooter,
  DialogHeader,
  DialogIcon,
  Input,
  MultiSelect,
  Select,
  useToast,
} from '@/ui'
import { errorText } from '@/utils/errors'
import styles from './GatewayKeyDialog.module.css'

type ExpiryMode = 'keep' | 'never' | '1h' | '1d' | '7d' | '30d'

const TTL_MS: Record<ExpiryMode, number | null> = {
  keep: null,
  never: null,
  '1h': 3_600_000,
  '1d': 86_400_000,
  '7d': 7 * 86_400_000,
  '30d': 30 * 86_400_000,
}

const TTL_LABELS: Record<ExpiryMode, string> = {
  keep: '保持当前有效期',
  never: '永不过期',
  '1h': '1 小时',
  '1d': '1 天',
  '7d': '7 天',
  '30d': '30 天',
}

interface GatewayKeyDialogProps {
  open: boolean
  /** 为空表示新建。 */
  keyData: GatewayKey | null
  providers: PublicProvider[]
  onClose: () => void
  onSaved: () => Promise<void> | void
}

export function GatewayKeyDialog({
  open,
  keyData,
  providers,
  onClose,
  onSaved,
}: GatewayKeyDialogProps) {
  const [name, setName] = useState('')
  const [allowedModels, setAllowedModels] = useState<string[]>([])
  const [expiryMode, setExpiryMode] = useState<ExpiryMode>('never')
  const [routeGroups, setRouteGroups] = useState<RouteGroup[]>([])
  const [saving, setSaving] = useState(false)
  const nameInputRef = useRef<HTMLInputElement>(null)
  const { showToast } = useToast()

  useEffect(() => {
    if (!open) return
    setName(keyData?.name ?? '')
    setAllowedModels(keyData?.allowedModels ?? [])
    setExpiryMode(keyData ? (keyData.expiresAtMs ? 'keep' : 'never') : 'never')
    setSaving(false)
    let cancelled = false
    fetchRouteGroups()
      .then((groups) => {
        if (!cancelled) setRouteGroups(groups)
      })
      .catch(() => {
        if (!cancelled) setRouteGroups([])
      })
    return () => {
      cancelled = true
    }
    // 仅在打开弹窗或切换编辑对象时重置草稿。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, keyData])

  const modelOptions = useMemo(() => {
    const out: Array<{ value: string; label: string }> = []
    const seen = new Set<string>()
    const push = (value: string, label: string) => {
      if (!value || seen.has(value)) return
      seen.add(value)
      out.push({ value, label })
    }
    for (const provider of providers) {
      push(`${provider.id}/*`, `${provider.name} · 全部模型`)
      const seenModels = new Set<string>()
      for (const raw of [
        ...provider.modelNames,
        ...Object.keys(provider.modelMap),
        ...provider.availableModels,
      ]) {
        const model = raw.trim()
        if (!model || seenModels.has(model)) continue
        seenModels.add(model)
        push(`${provider.id}/${model}`, `${provider.name} · ${model}`)
      }
    }
    for (const group of routeGroups) {
      push(group.modelId, `路由组 · ${group.name}`)
    }
    return out
  }, [providers, routeGroups])

  const expiryOptions = useMemo(() => {
    const modes: ExpiryMode[] = keyData?.expiresAtMs
      ? ['keep', 'never', '1h', '1d', '7d', '30d']
      : ['never', '1h', '1d', '7d', '30d']
    return modes.map((mode) => ({ value: mode, label: TTL_LABELS[mode] }))
  }, [keyData])

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const trimmedName = name.trim()
    if (!trimmedName) {
      showToast('error', '网关密钥名称不能为空')
      return
    }
    setSaving(true)
    try {
      if (keyData) {
        const ttl = TTL_MS[expiryMode]
        await updateGatewayKey(keyData.id, {
          name: trimmedName,
          allowedModels,
          ...(expiryMode === 'keep'
            ? {}
            : ttl !== null
              ? { ttlMs: ttl }
              : { clearExpiry: true }),
        })
        showToast('success', `网关密钥「${trimmedName}」已保存`)
      } else {
        const ttl = TTL_MS[expiryMode]
        await createGatewayKey({
          name: trimmedName,
          allowedModels,
          ...(ttl !== null ? { ttlMs: ttl } : {}),
        })
        showToast('success', `网关密钥「${trimmedName}」已创建`)
      }
      await onSaved()
      onClose()
    } catch (err) {
      showToast('error', `${keyData ? '保存' : '创建'}网关密钥失败：${errorText(err)}`)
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
        title={keyData ? '编辑网关密钥' : '新建网关密钥'}
        subtitle={keyData ? keyData.keyPreview : '为其他工具或调用方分配独立的 API Key'}
        leading={
          <DialogIcon>
            <KeyRound size={18} strokeWidth={1.8} />
          </DialogIcon>
        }
      />
      <form className={styles.form} onSubmit={(event) => void handleSubmit(event)}>
        <DialogBody className={styles.body}>
          <label className={styles.field}>
            <span className={styles.label}>名称</span>
            <Input
              ref={nameInputRef}
              size="md"
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="例如：团队共享 / 外部客户端"
              aria-label="网关密钥名称"
              maxLength={48}
              spellCheck={false}
              autoComplete="off"
            />
            <p className={styles.hint}>名称用于在用量与请求列表中区分该密钥的调用。</p>
          </label>

          <div className={styles.field}>
            <span className={styles.label}>模型范围</span>
            <MultiSelect
              label="模型范围"
              values={allowedModels}
              onChange={setAllowedModels}
              options={modelOptions}
              placeholder={allowedModels.length ? `已选择 ${allowedModels.length} 项` : '留空表示允许全部模型'}
              emptyText="暂无可用模型，请先配置供应商"
              size="md"
              width="full"
            />
            <p className={styles.hint}>
              所选范围之外的请求会被拒绝；选择「全部模型」通配项可放行该供应商下的所有模型。
            </p>
          </div>

          <div className={styles.field}>
            <span className={styles.label}>有效期</span>
            <Select
              value={expiryMode}
              onChange={(value) => setExpiryMode(value as ExpiryMode)}
              label="网关密钥有效期"
              size="md"
              width="full"
              options={expiryOptions}
            />
            <p className={styles.hint}>
              {expiryMode === 'keep'
                ? '保持当前截止时间不变。'
                : expiryMode === 'never'
                  ? '长期有效，直到手动停用或删除。'
                  : `从${keyData ? '现在' : '创建时刻'}起 ${TTL_LABELS[expiryMode]}后自动失效。`}
            </p>
          </div>
        </DialogBody>
        <DialogFooter>
          <Button type="button" variant="secondary" size="md" onClick={onClose} disabled={saving}>
            取消
          </Button>
          <Button type="submit" variant="primary" size="md" disabled={saving}>
            {saving ? '保存中…' : keyData ? '保存修改' : '创建密钥'}
          </Button>
        </DialogFooter>
      </form>
    </Dialog>
  )
}
