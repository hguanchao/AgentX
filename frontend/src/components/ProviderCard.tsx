import type { CSSProperties, PointerEvent as ReactPointerEvent } from 'react'
import type { ProviderBalance, PublicProvider } from '@/api/client'
import { GripVertical } from 'lucide-react'
import { ClaudeLogo, CodexLogo } from '@/components/BrandLogos'
import { Switch } from '@/ui'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import { formatTime, formatUsd } from '@/utils/format'
import { useProviderFavicon } from '@/utils/providerFavicon'
import styles from './ProviderCard.module.css'

interface ProviderCardProps {
  provider: PublicProvider
  balance?: ProviderBalance
  index: number
  onToggle: (id: string) => void
  onEdit: (id: string) => void
  reorderEnabled?: boolean
  dragging?: boolean
  dropEdge?: 'before' | 'after' | null
  onGripPointerDown?: (event: ReactPointerEvent<HTMLElement>) => void
}

export function ProviderCard({
  provider,
  balance,
  index,
  onToggle,
  onEdit,
  reorderEnabled = false,
  dragging = false,
  dropEdge = null,
  onGripPointerDown,
}: ProviderCardProps) {
  const style: CSSProperties = { animationDelay: `${Math.min(index, 6) * 30}ms` }
  const modelPreview = provider.modelNames.slice(0, 3).join('、')
  const moreModels =
    provider.modelNames.length > 3 ? ` 等 ${provider.modelNames.length} 个` : ''
  const activeAccounts = provider.accounts.filter(
    (account) => account.enabled && account.status === 'active',
  ).length
  const hasUsableCredential =
    provider.authMode === 'subscription'
      ? activeAccounts > 0
      : provider.apiKeyCount > 0
  const keyLabel =
    provider.authMode === 'subscription'
      ? `${activeAccounts}/${provider.accounts.length} 个账号可用`
      : provider.apiKeyCount > 0
        ? `${provider.apiKeyCount} 个密钥`
        : '未配置密钥'
  const subscriptionLabel =
    provider.subscriptionKind === 'codex' ? 'Codex 订阅' : 'Claude 订阅'
  const hasCustom =
    Object.keys(provider.headers).length > 0 || Object.keys(provider.extraBody).length > 0
  const subscriptionBrand =
    provider.authMode === 'subscription' ? provider.subscriptionKind : null
  const faviconSrc = useProviderFavicon(provider)

  return (
    <article
      className={`anim ${styles.row}`}
      style={style}
      data-enabled={provider.enabled}
      data-draggable={reorderEnabled ? 'true' : undefined}
      data-dragging={dragging ? 'true' : undefined}
      data-drop-edge={dropEdge ?? undefined}
      data-provider-drag-id={provider.id}
      data-provider-drag-kind="provider"
      tabIndex={0}
      onClick={() => onEdit(provider.id)}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget) return
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          onEdit(provider.id)
        }
      }}
    >
      {reorderEnabled ? (
        <span
          className={styles.grip}
          title="拖拽调整顺序"
          aria-hidden="true"
          onPointerDown={(event) => {
            event.stopPropagation()
            onGripPointerDown?.(event)
          }}
          onClick={(event) => event.stopPropagation()}
        >
          <GripVertical size={15} strokeWidth={1.8} />
        </span>
      ) : null}
      <div
        className={styles.avatar}
        style={
          subscriptionBrand
            ? undefined
            : {
                color: provider.accent,
                background: `${provider.accent}1a`,
                borderColor: `${provider.accent}33`,
              }
        }
        data-brand={subscriptionBrand ?? undefined}
        aria-hidden="true"
      >
        {subscriptionBrand === 'claudeCode' ? (
          <ClaudeLogo size={26} />
        ) : subscriptionBrand === 'codex' ? (
          <CodexLogo size={26} />
        ) : faviconSrc ? (
          <img className={styles.favicon} src={faviconSrc} alt="" />
        ) : (
          provider.name.charAt(0).toUpperCase()
        )}
      </div>

      <div className={styles.content}>
        <div className={styles.titleRow}>
          <h3 className={styles.name}>{provider.name}</h3>
          <span className={styles.protocol}>{PROTOCOL_LABELS[provider.protocol]}</span>
          {provider.authMode === 'subscription' ? (
            <span className={styles.subTag}>{subscriptionLabel}</span>
          ) : null}
          {!provider.enabled ? <span className={styles.disabledTag}>已停用</span> : null}
        </div>

        <div className={styles.meta}>
          <span className={styles.url} title={provider.baseUrl}>
            {provider.baseUrl}
          </span>
          <span className={styles.sep} aria-hidden="true">
            ·
          </span>
          <span
            className={styles.metaItem}
            title={
              provider.modelNames.length > 0
                ? provider.modelNames.join('、')
                : '尚未配置模型'
            }
          >
            <strong>{provider.models}</strong> 个模型
            {provider.modelNames.length > 0 ? (
              <span className={styles.metaDetail}>
                {' '}
                {modelPreview}
                {moreModels}
              </span>
            ) : null}
          </span>
          <span className={styles.sep} aria-hidden="true">
            ·
          </span>
          {balance ? (
            <>
              <span
                className={styles.balance}
                title={`${balance.source} 余额 · ${formatTime(balance.updatedAtMs)} 更新`}
              >
                {formatUsd(balance.amountUsd)}
              </span>
              <span className={styles.sep} aria-hidden="true">
                ·
              </span>
            </>
          ) : null}
          <span
            className={styles.credential}
            data-state={hasUsableCredential ? 'on' : 'off'}
            title={keyLabel}
          >
            <i className={styles.dot} aria-hidden="true" />
            {keyLabel}
          </span>
          {hasCustom ? (
            <span className={styles.metaTag} title="配置了自定义请求头或额外请求体">
              自定义请求
            </span>
          ) : null}
        </div>
      </div>

      <div className={styles.actions} onClick={(event) => event.stopPropagation()}>
        <div className={styles.toggleWrap}>
          <Switch
            checked={provider.enabled}
            onChange={() => onToggle(provider.id)}
            label={`${provider.enabled ? '停用' : '启用'} ${provider.name}`}
          />
        </div>
      </div>
    </article>
  )
}