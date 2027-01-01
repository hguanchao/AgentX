import type { CSSProperties, DragEvent } from 'react'
import { GripVertical, Plug } from 'lucide-react'
import type { PluginProviderInfo } from '@/api/client'
import { PluginIcon } from '@/components/PluginIcon'
import { Toggle } from '@/components/Toggle'
import { pluginSpecPackage } from '@/utils/pluginIcons'
import { providerAccountTitle, providerSignInExpired } from '@/utils/pluginProvider'
import styles from './ProviderCard.module.css'

const MODEL_PROTOCOL_LABELS: Record<string, string> = {
  openai: 'OpenAI Chat',
  responses: 'Responses',
  anthropic: 'Anthropic',
  gemini: 'Gemini',
}

/** 供应商级协议：优先取账号模型的实际协议；没有模型时按插件声明的 npm 推断。 */
function protocolLabels(provider: PluginProviderInfo): string[] {
  const labels: string[] = []
  for (const model of provider.models) {
    if (!model.protocol) continue
    const label = MODEL_PROTOCOL_LABELS[model.protocol]
    if (label && !labels.includes(label)) labels.push(label)
  }
  if (labels.length > 0) return labels
  switch (provider.npm) {
    case '@ai-sdk/anthropic':
    case '@ai-sdk/google-vertex/anthropic':
      return ['Anthropic']
    case '@ai-sdk/openai':
    case '@ai-sdk/azure':
      return ['Responses']
    case '@ai-sdk/google':
      return ['Gemini']
    case '@ai-sdk/github-copilot':
      return ['OpenAI Chat']
    default:
      return provider.npm ? ['OpenAI Chat'] : []
  }
}

interface PluginProviderCardProps {
  provider: PluginProviderInfo
  /** Resolved icon value (bundled name, URL or data URI) from the plugin/market. */
  icon: string | null
  index: number
  onManage: () => void
  onToggle: (id: string) => void
  reorderEnabled?: boolean
  dragging?: boolean
  dropEdge?: 'before' | 'after' | null
  onDragStart?: (event: DragEvent<HTMLElement>) => void
  onDragOver?: (event: DragEvent<HTMLElement>) => void
  onDragLeave?: (event: DragEvent<HTMLElement>) => void
  onDrop?: (event: DragEvent<HTMLElement>) => void
  onDragEnd?: () => void
}

/**
 * A signed-in plugin provider in the providers list at the top of the page,
 * styled like {@link ProviderCard}'s rows: models and accounts are read-only
 * here, account login/logout lives in the 「插件供应商」 section below.
 */
export function PluginProviderCard({
  provider,
  icon,
  index,
  onManage,
  onToggle,
  reorderEnabled = false,
  dragging = false,
  dropEdge = null,
  onDragStart,
  onDragOver,
  onDragLeave,
  onDrop,
  onDragEnd,
}: PluginProviderCardProps) {
  const style: CSSProperties = { animationDelay: `${Math.min(index, 6) * 30}ms` }
  // 只统计 AgentX 能转发且已选中的模型；账号返回但暂不支持转发的模型不当作可用模型展示。
  const supportedModels = provider.models.filter(
    (model) => Boolean(model.protocol) && model.selected !== false,
  )
  const unsupportedCount = provider.models.filter(
    (model) => model.selected !== false && !model.protocol,
  ).length
  const modelNames = supportedModels.map((model) => `${provider.id}/${model.id}`)
  const modelPreview = modelNames.slice(0, 3).join('、')
  const moreModels = modelNames.length > 3 ? ` 等 ${modelNames.length} 个` : ''
  const modelTitle =
    modelNames.length > 0
      ? `${modelNames.join('、')}${unsupportedCount > 0 ? `（另有 ${unsupportedCount} 个模型使用暂不支持的协议）` : ''}`
      : provider.models.length > 0
        ? '未选择模型'
        : unsupportedCount > 0
          ? `账号返回的 ${unsupportedCount} 个模型使用 AgentX 暂不支持的协议`
          : '账号暂未返回可用模型'
  const protocols = protocolLabels(provider)
  const accountCount = provider.accounts.length
  const expiredAccounts = provider.accounts.filter((account) => Boolean(account.lapsed))
  const signInExpired = providerSignInExpired(provider)
  const expiredTitle =
    expiredAccounts.length > 0
      ? `${expiredAccounts.map(providerAccountTitle).join('、')} 登录已过期，请重新登录`
      : provider.listError
  const endpointLabel =
    provider.api || provider.website || pluginSpecPackage(provider.spec) || '订阅供应商'

  return (
    <article
      className={`anim ${styles.row}`}
      style={style}
      data-enabled={provider.enabled}
      data-draggable={reorderEnabled ? 'true' : undefined}
      data-dragging={dragging ? 'true' : undefined}
      data-drop-edge={dropEdge ?? undefined}
      draggable={reorderEnabled}
      onDragStart={onDragStart}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
      onDragEnd={onDragEnd}
      tabIndex={0}
      onClick={onManage}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget) return
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          onManage()
        }
      }}
    >
      {reorderEnabled ? (
        <span
          className={styles.grip}
          title="拖拽调整顺序"
          aria-hidden="true"
          onClick={(event) => event.stopPropagation()}
        >
          <GripVertical size={15} strokeWidth={1.8} />
        </span>
      ) : null}
      <div className={styles.avatar} data-brand="plugin" aria-hidden="true">
        <PluginIcon
          icon={icon}
          size={22}
          fallback={<Plug size={20} strokeWidth={1.7} aria-hidden="true" />}
        />
      </div>

      <div className={styles.content}>
        <div className={styles.titleRow}>
          <h3 className={styles.name}>{provider.name}</h3>
          {protocols.map((label) => (
            <span key={label} className={styles.protocol}>
              {label}
            </span>
          ))}
          <span className={styles.subTag}>订阅供应商</span>
          {!provider.enabled ? <span className={styles.disabledTag}>已停用</span> : null}
          {signInExpired ? (
            <span className={styles.disabledTag} title={expiredTitle}>
              登录已过期
            </span>
          ) : provider.listError ? (
            <span className={styles.disabledTag} title={provider.listError}>
              模型获取失败
            </span>
          ) : null}
        </div>

        <div className={styles.meta}>
          <span className={styles.url} title={endpointLabel}>
            {endpointLabel}
          </span>
          <span className={styles.sep} aria-hidden="true">
            ·
          </span>
          <span
            className={styles.metaItem}
            title={modelTitle}
          >
            {provider.models.length > 0 && modelNames.length === 0 ? (
              <strong>未选择模型</strong>
            ) : (
              <>
                <strong>{modelNames.length}</strong> 个模型
              </>
            )}
            {modelNames.length > 0 ? (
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
          <span
            className={styles.credential}
            data-state={accountCount > 0 && expiredAccounts.length < accountCount ? 'on' : 'off'}
            title={`${accountCount} 个订阅账号`}
          >
            <i className={styles.dot} aria-hidden="true" />
            {accountCount} 个账号
          </span>
        </div>
      </div>

      <div className={styles.actions} onClick={(event) => event.stopPropagation()}>
        <button
          type="button"
          className={styles.editBtn}
          onClick={onManage}
          aria-label={`管理 ${provider.name} 的账号`}
        >
          管理账号
        </button>
        <div className={styles.toggleWrap}>
          <Toggle
            checked={provider.enabled}
            onChange={() => onToggle(provider.id)}
            label={`${provider.enabled ? '停用' : '启用'} ${provider.name}`}
          />
        </div>
      </div>
    </article>
  )
}
