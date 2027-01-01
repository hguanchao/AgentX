import { Plus, X } from 'lucide-react'
import type { ClientIdentity } from '@/api/client'
import { CLIENT_IDENTITY_OPTIONS } from '@/constants/clientIdentity'
import { Button, Input, Select, Textarea } from '@/ui'
import type { HeaderRow } from '@/utils/providerAdvanced'
import styles from './ProviderAdvancedFields.module.css'

const CLIENT_IDENTITY_SELECT_OPTIONS = CLIENT_IDENTITY_OPTIONS.map((option) => ({
  value: option.value,
  label: option.label,
  description: option.sample,
}))

interface ProviderAdvancedFieldsProps {
  clientIdentity: ClientIdentity
  onClientIdentityChange: (value: ClientIdentity) => void
  headers: HeaderRow[]
  onAddHeader: () => void
  onUpdateHeader: (key: number, patch: Partial<Omit<HeaderRow, 'key'>>) => void
  onRemoveHeader: (key: number) => void
  extraBodyText: string
  onExtraBodyTextChange: (value: string) => void
}

/**
 * Shared advanced-settings body for custom API providers and subscription providers.
 * Keeps client identity, custom headers and extra request body identical in both dialogs.
 */
export function ProviderAdvancedFields({
  clientIdentity,
  onClientIdentityChange,
  headers,
  onAddHeader,
  onUpdateHeader,
  onRemoveHeader,
  extraBodyText,
  onExtraBodyTextChange,
}: ProviderAdvancedFieldsProps) {
  const clientIdentitySample =
    CLIENT_IDENTITY_OPTIONS.find((option) => option.value === clientIdentity)?.sample ??
    CLIENT_IDENTITY_OPTIONS[0]?.sample ??
    ''

  return (
    <div className={styles.body}>
      <div className={styles.block}>
        <div className={styles.blockHead}>
          <span className={styles.blockTitle}>客户端标识</span>
        </div>
        <Select
          value={clientIdentity}
          onChange={(value) => onClientIdentityChange(value as ClientIdentity)}
          label="客户端标识"
          options={CLIENT_IDENTITY_SELECT_OPTIONS}
          size="sm"
          width="full"
        />
        <p className={styles.clientIdentitySample} title={clientIdentitySample}>
          {clientIdentitySample}
        </p>
        <p className={styles.clientIdentityHint}>
          透传时发送调用方 Agent 的 User-Agent；选择客户端时固定发送对应客户端的
          User-Agent。自定义请求头中的 User-Agent 优先。
        </p>
      </div>

      <div className={styles.block}>
        <div className={styles.blockHead}>
          <span className={styles.blockTitle}>自定义请求头</span>
          <Button type="button" variant="link" size="sm" onClick={onAddHeader}>
            <Plus size={12} aria-hidden="true" />
            添加请求头
          </Button>
        </div>
        {headers.length === 0 ? (
          <div className={styles.emptyRow}>暂未配置自定义请求头</div>
        ) : (
          <div className={styles.headerRows}>
            {headers.map((row) => (
              <div key={row.key} className={styles.editRow}>
                <Input
                  size="sm"
                  className={styles.editInput}
                  value={row.name}
                  onChange={(event) => onUpdateHeader(row.key, { name: event.target.value })}
                  placeholder="请求头名称"
                  aria-label="请求头名称"
                  spellCheck={false}
                />
                <Input
                  size="sm"
                  className={styles.editInput}
                  value={row.value}
                  onChange={(event) => onUpdateHeader(row.key, { value: event.target.value })}
                  placeholder="请求头值"
                  aria-label="请求头值"
                  spellCheck={false}
                />
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  iconOnly
                  onClick={() => onRemoveHeader(row.key)}
                  aria-label="删除请求头"
                >
                  <X size={14} strokeWidth={1.8} aria-hidden="true" />
                </Button>
              </div>
            ))}
          </div>
        )}
      </div>

      <div className={styles.block}>
        <div className={styles.blockHead}>
          <span className={styles.blockTitle}>额外请求体</span>
        </div>
        <Textarea
          mono
          value={extraBodyText}
          onChange={(event) => onExtraBodyTextChange(event.target.value)}
          placeholder={'{\n  "service_tier": "flex"\n}'}
          rows={3}
          spellCheck={false}
          aria-label="额外请求体 JSON"
        />
      </div>
    </div>
  )
}
