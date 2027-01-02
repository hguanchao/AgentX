import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { PointerEvent as ReactPointerEvent } from 'react'
import { Boxes, Plus, Search, X } from 'lucide-react'
import {
  reorderPluginProviders,
  reorderProviders,
  setPluginProviderEnabled,
  type PluginProviderInfo,
  type PluginProvidersCatalog,
  type ProviderBalance,
  type PublicProvider,
} from '@/api/client'
import { PluginProviderCard } from '@/components/PluginProviderCard'
import { PluginProvidersSection } from '@/components/PluginProvidersSection'
import { ProviderCard } from '@/components/ProviderCard'
import { SubscriptionAccountsSection } from '@/components/SubscriptionAccountsSection'
import { useSlashSearchFocus } from '@/hooks/useSlashSearchFocus'
import { Button, Input, StateView, Tabs, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import { providerIconValue } from '@/utils/pluginIcons'
import styles from './ProvidersView.module.css'

type StatusFilter = 'all' | 'enabled' | 'disabled'
type DragKind = 'provider' | 'plugin'

const FILTERS: Array<{ value: StatusFilter; label: string }> = [
  { value: 'all', label: '全部' },
  { value: 'enabled', label: '已启用' },
  { value: 'disabled', label: '已停用' },
]

interface ProvidersViewProps {
  providers: PublicProvider[]
  balances: Record<string, ProviderBalance>
  onToggle: (id: string) => void
  onEdit: (id: string) => void
  onAdd: () => void
  onChanged: () => Promise<void> | void
  onProvidersUpdated?: (providers: PublicProvider[]) => void
  /** 供应商列表是否非空（含已登录的插件供应商），用于标题栏「添加供应商」按钮。 */
  onHasProvidersChange?: (hasAny: boolean) => void
  /** 已登录插件供应商数量同步给侧栏角标，避免角标只统计自定义供应商。 */
  onPluginProviderCountChange?: (count: number) => void
}

export function ProvidersView({
  providers,
  balances,
  onToggle,
  onEdit,
  onAdd,
  onChanged,
  onProvidersUpdated,
  onHasProvidersChange,
  onPluginProviderCountChange,
}: ProvidersViewProps) {
  const [query, setQuery] = useState('')
  const [status, setStatus] = useState<StatusFilter>('all')
  const [pluginCatalog, setPluginCatalog] = useState<PluginProvidersCatalog | null>(null)
  const [pluginDialogId, setPluginDialogId] = useState<string | null>(null)
  const [dragId, setDragId] = useState<string | null>(null)
  const [dragKind, setDragKind] = useState<DragKind | null>(null)
  const [dropTarget, setDropTarget] = useState<{ id: string; after: boolean } | null>(null)
  const [reordering, setReordering] = useState(false)
  const [pluginSyncToken, setPluginSyncToken] = useState(0)
  const dragRef = useRef<{ id: string; kind: DragKind } | null>(null)
  const dropRef = useRef<{ id: string; after: boolean } | null>(null)
  const dragCleanupRef = useRef<(() => void) | null>(null)
  const searchRef = useRef<HTMLInputElement>(null)
  const { showToast } = useToast()
  useSlashSearchFocus(searchRef)

  useEffect(() => () => dragCleanupRef.current?.(), [])

  const handleCatalogChange = useCallback((next: PluginProvidersCatalog) => {
    setPluginCatalog(next)
  }, [])

  // 已登录的插件供应商进入上方供应商列表；未登录只在下方「插件供应商」区显示登录入口。
  const pluginProviders = useMemo<PluginProviderInfo[]>(() => {
    if (!pluginCatalog || pluginCatalog.state !== 'ready') return []
    return pluginCatalog.providers.filter(
      (provider) => provider.signedIn && provider.accounts.length > 0,
    )
  }, [pluginCatalog])

  const totalProviders = providers.length + pluginProviders.length

  const counts = useMemo<Record<StatusFilter, number>>(
    () => ({
      all: totalProviders,
      enabled:
        providers.filter((provider) => provider.enabled).length +
        pluginProviders.filter((provider) => provider.enabled).length,
      disabled:
        providers.filter((provider) => !provider.enabled).length +
        pluginProviders.filter((provider) => !provider.enabled).length,
    }),
    [pluginProviders, providers, totalProviders],
  )

  const totalModels = useMemo(
    () =>
      providers.reduce((sum, provider) => sum + provider.models, 0) +
      pluginProviders.reduce(
        (sum, provider) =>
          sum + provider.models.filter((model) => model.selected !== false).length,
        0,
      ),
    [pluginProviders, providers],
  )

  const keyword = query.trim().toLowerCase()

  const filtered = useMemo(() => {
    return providers.filter((provider) => {
      if (status === 'enabled' && !provider.enabled) return false
      if (status === 'disabled' && provider.enabled) return false
      if (!keyword) return true
      const haystack = [provider.name, provider.baseUrl, ...provider.modelNames]
        .join('\n')
        .toLowerCase()
      return haystack.includes(keyword)
    })
  }, [keyword, providers, status])

  const filteredPlugins = useMemo(() => {
    return pluginProviders.filter((provider) => {
      if (status === 'enabled' && !provider.enabled) return false
      if (status === 'disabled' && provider.enabled) return false
      if (!keyword) return true
      const haystack = [
        provider.name,
        provider.id,
        provider.api,
        provider.spec,
        ...provider.models.map((model) => `${provider.id}/${model.id}`),
      ]
        .join('\n')
        .toLowerCase()
      return haystack.includes(keyword)
    })
  }, [keyword, pluginProviders, status])

  const clearFilters = () => {
    setQuery('')
    setStatus('all')
  }

  const canReorder = status === 'all' && keyword === '' && providers.length > 1 && !reordering
  const canReorderPlugins =
    status === 'all' && keyword === '' && pluginProviders.length > 1 && !reordering

  const computeReorder = (ids: string[], sourceId: string, targetId: string, after: boolean) => {
    const from = ids.indexOf(sourceId)
    const targetIndex = ids.indexOf(targetId)
    if (from < 0 || targetIndex < 0) return null
    const remaining = ids.filter((id) => id !== sourceId)
    let insertAt = targetIndex + (after ? 1 : 0)
    if (from < targetIndex) insertAt -= 1
    insertAt = Math.max(0, Math.min(remaining.length, insertAt))
    remaining.splice(insertAt, 0, sourceId)
    return remaining.every((id, index) => id === ids[index]) ? null : remaining
  }

  const commitReorder = async (
    kind: DragKind,
    sourceId: string,
    targetId: string,
    after: boolean,
  ) => {
    if (kind === 'provider') {
      const ids = providers.map((provider) => provider.id)
      const remaining = computeReorder(ids, sourceId, targetId, after)
      if (!remaining) return
      setReordering(true)
      try {
        const ordered = await reorderProviders(remaining)
        // Apply the server-confirmed order right away; onChanged refreshes
        // derived state (agents model catalogs etc.) in the background.
        onProvidersUpdated?.(ordered)
        await onChanged()
        showToast('success', '供应商顺序已保存')
      } catch (err) {
        showToast('error', `供应商排序保存失败：${errorText(err)}`)
      } finally {
        setReordering(false)
      }
      return
    }
    const ids = pluginProviders.map((provider) => provider.id)
    const remaining = computeReorder(ids, sourceId, targetId, after)
    if (!remaining) return
    setReordering(true)
    try {
      const next = await reorderPluginProviders(remaining)
      setPluginCatalog(next)
      setPluginSyncToken((value) => value + 1)
      showToast('success', '供应商顺序已保存')
    } catch (err) {
      showToast('error', `供应商排序保存失败：${errorText(err)}`)
    } finally {
      setReordering(false)
    }
  }

  const handleGripPointerDown = (
    event: ReactPointerEvent<HTMLElement>,
    id: string,
    kind: DragKind,
  ) => {
    if (event.button !== 0) return
    if (kind === 'provider' && !canReorder) return
    if (kind === 'plugin' && !canReorderPlugins) return
    event.preventDefault()
    dragCleanupRef.current?.()
    const pointerId = event.pointerId
    const scroller = event.currentTarget.closest('main')
    const sourceCard = event.currentTarget.closest<HTMLElement>('[data-provider-drag-id]')
    const sourceRect = sourceCard?.getBoundingClientRect() ?? null
    const startX = event.clientX
    const startY = event.clientY
    dragRef.current = { id, kind }
    dropRef.current = null
    setDragId(id)
    setDragKind(kind)
    setDropTarget(null)

    // Drag lift：克隆被拖拽卡片作为浮层，原位置保留虚线槽位，其余行降低存在感。
    const ghost = document.createElement('div')
    ghost.className = styles.dragGhost ?? ''
    ghost.setAttribute('aria-hidden', 'true')
    ghost.setAttribute('inert', '')
    let hasGhost = false
    let previousCursor = ''
    let previousUserSelect = ''
    if (sourceCard && sourceRect) {
      ghost.style.left = `${sourceRect.left}px`
      ghost.style.top = `${sourceRect.top}px`
      ghost.style.width = `${sourceRect.width}px`
      ghost.style.height = `${sourceRect.height}px`
      const lifted = sourceCard.cloneNode(true) as HTMLElement
      lifted.classList.remove('anim')
      if (styles.dragGhostCard) lifted.classList.add(styles.dragGhostCard)
      lifted.removeAttribute('data-provider-drag-id')
      lifted.removeAttribute('data-provider-drag-kind')
      lifted.removeAttribute('data-dragging')
      lifted.removeAttribute('data-drop-edge')
      lifted.removeAttribute('data-draggable')
      lifted.removeAttribute('tabindex')
      lifted.style.animationDelay = ''
      ghost.appendChild(lifted)
      document.body.appendChild(ghost)
      hasGhost = true
      previousCursor = document.body.style.cursor
      previousUserSelect = document.body.style.userSelect
      document.body.style.cursor = 'grabbing'
      document.body.style.userSelect = 'none'
    }

    let lastY = event.clientY
    const updateTarget = () => {
      if (scroller) {
        const rect = scroller.getBoundingClientRect()
        const edge = 48
        if (lastY < rect.top + edge) {
          scroller.scrollTop -= Math.max(6, (rect.top + edge - lastY) * 0.35)
        } else if (lastY > rect.bottom - edge) {
          scroller.scrollTop += Math.max(6, (lastY - (rect.bottom - edge)) * 0.35)
        }
      }
      const cards = Array.from(
        document.querySelectorAll<HTMLElement>('[data-provider-drag-id]'),
      )
      let next: { id: string; after: boolean } | null = null
      let nearest = Number.POSITIVE_INFINITY
      for (const card of cards) {
        if (card.dataset.providerDragKind !== kind) continue
        const cardId = card.dataset.providerDragId ?? ''
        if (!cardId || cardId === id) continue
        const rect = card.getBoundingClientRect()
        if (lastY < rect.top - 24 || lastY > rect.bottom + 24) continue
        if (lastY >= rect.top && lastY <= rect.bottom) {
          next = { id: cardId, after: lastY > rect.top + rect.height / 2 }
          break
        }
        const center = rect.top + rect.height / 2
        const distance = Math.abs(lastY - center)
        if (distance < nearest) {
          nearest = distance
          next = { id: cardId, after: lastY > center }
        }
      }
      const previous = dropRef.current
      if (previous?.id !== next?.id || previous?.after !== next?.after) {
        dropRef.current = next
        setDropTarget(next)
      }
    }
    const onMove = (e: PointerEvent) => {
      if (e.pointerId !== pointerId) return
      lastY = e.clientY
      if (hasGhost) {
        ghost.style.transform = `translate3d(${e.clientX - startX}px, ${e.clientY - startY}px, 0)`
      }
      updateTarget()
    }
    const cleanup = () => {
      document.removeEventListener('pointermove', onMove)
      document.removeEventListener('pointerup', onUp)
      document.removeEventListener('pointercancel', onCancel)
      window.removeEventListener('blur', onWindowBlur)
      if (hasGhost) {
        ghost.remove()
        document.body.style.cursor = previousCursor
        document.body.style.userSelect = previousUserSelect
      }
      dragCleanupRef.current = null
      dragRef.current = null
      dropRef.current = null
      setDragId(null)
      setDragKind(null)
      setDropTarget(null)
    }
    const finish = () => {
      const active = dragRef.current
      const target = dropRef.current
      cleanup()
      if (!active || !target || target.id === active.id) return
      void commitReorder(active.kind, active.id, target.id, target.after)
    }
    const onUp = (e: PointerEvent) => {
      if (e.pointerId === pointerId) finish()
    }
    const onCancel = (e: PointerEvent) => {
      if (e.pointerId === pointerId) cleanup()
    }
    const onWindowBlur = () => cleanup()
    dragCleanupRef.current = cleanup
    document.addEventListener('pointermove', onMove)
    document.addEventListener('pointerup', onUp)
    document.addEventListener('pointercancel', onCancel)
    window.addEventListener('blur', onWindowBlur)
  }

  const handlePluginToggle = useCallback(
    async (id: string) => {
      const current = pluginProviders.find((provider) => provider.id === id)
      if (!current) return
      const nextEnabled = !current.enabled
      const previous = pluginCatalog
      if (previous) {
        setPluginCatalog({
          ...previous,
          providers: previous.providers.map((provider) =>
            provider.id === id ? { ...provider, enabled: nextEnabled } : provider,
          ),
        })
      }
      try {
        const next = await setPluginProviderEnabled(id, nextEnabled)
        setPluginCatalog(next)
        setPluginSyncToken((value) => value + 1)
        showToast('success', `${current.name} 已${nextEnabled ? '启用' : '停用'}`)
      } catch (err) {
        if (previous) setPluginCatalog(previous)
        showToast(
          'error',
          `${nextEnabled ? '启用' : '停用'} ${current.name} 失败：${errorText(err)}`,
        )
      }
    },
    [pluginCatalog, pluginProviders, showToast],
  )

  const hasProviders = totalProviders > 0

  useEffect(() => {
    onHasProvidersChange?.(hasProviders)
  }, [hasProviders, onHasProvidersChange])

  useEffect(() => {
    onPluginProviderCountChange?.(pluginProviders.length)
  }, [pluginProviders.length, onPluginProviderCountChange])

  return (
    <div className={styles.wrap}>
      {!hasProviders ? (
        <div className={styles.emptyList}>
          <span className={styles.emptyIcon} aria-hidden="true">
            <Boxes size={18} strokeWidth={1.7} />
          </span>
          <div className={styles.emptyText}>
            <strong>还没有配置供应商</strong>
            <span>添加自定义 API 供应商，或在下方登录 WorkBuddy、QwenWork 等订阅账号。</span>
          </div>
          <Button type="button"  variant="secondary" size="md" onClick={onAdd}>
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            添加供应商
          </Button>
        </div>
      ) : (
        <>
          <div className={styles.toolbar}>
            <Tabs
              variant="tabs"
              label="按状态筛选"
              value={status}
              onChange={setStatus}
              options={FILTERS.map((filter) => ({
                value: filter.value,
                label: (
                  <>
                    {filter.label}
                    <span className={styles.filterCount}>{counts[filter.value]}</span>
                  </>
                ),
              }))}
            />

            <div className={styles.toolbarRight}>
              <div className={styles.summary}>
                共 {totalProviders} 个供应商 · {totalModels} 个模型
              </div>
              <Input
                ref={searchRef}
                size="sm"
                wrapperClassName={styles.searchWrap}
                prefix={<Search size={15} aria-hidden="true" />}
                suffix={
                  query ? (
                    <button
                      type="button"
                      className={styles.clearSearch}
                      onClick={() => setQuery('')}
                      aria-label="清空搜索"
                    >
                      <X size={13} strokeWidth={2} aria-hidden="true" />
                    </button>
                  ) : (
                    <kbd className={styles.searchKbd} aria-hidden="true">
                      /
                    </kbd>
                  )
                }
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Escape' && query) {
                    event.preventDefault()
                    setQuery('')
                  }
                }}
                placeholder="搜索名称、地址或模型"
                aria-label="搜索供应商"
                spellCheck={false}
              />
            </div>
          </div>

          {filtered.length === 0 && filteredPlugins.length === 0 ? (
            <div className={styles.noMatch}>
              <StateView
                size="sm"
                icon={<Search size={17} strokeWidth={1.7} />}
                title="没有匹配的供应商"
                description="试试调整搜索关键词或筛选条件。"
                actions={
                  <Button type="button" variant="secondary" size="sm" onClick={clearFilters}>
                    清除筛选
                  </Button>
                }
              />
            </div>
          ) : (
            <div
              className={styles.listPanel}
              data-dragging={dragKind ? 'true' : undefined}
            >
              {filtered.map((provider, index) => (
                <ProviderCard
                  key={provider.id}
                  provider={provider}
                  balance={balances[provider.id]}
                  index={index}
                  onToggle={onToggle}
                  onEdit={onEdit}
                  reorderEnabled={canReorder}
                  dragging={dragKind === 'provider' && dragId === provider.id}
                  dropEdge={
                    dragKind === 'provider' && dropTarget?.id === provider.id
                      ? dropTarget.after
                        ? 'after'
                        : 'before'
                      : null
                  }
                  onGripPointerDown={(event) => handleGripPointerDown(event, provider.id, 'provider')}
                />
              ))}
              {filteredPlugins.map((provider, index) => (
                <PluginProviderCard
                  key={`plugin-${provider.id}`}
                  provider={provider}
                  icon={providerIconValue(provider)}
                  index={filtered.length + index}
                  onManage={() => setPluginDialogId(provider.id)}
                  onToggle={(id) => void handlePluginToggle(id)}
                  reorderEnabled={canReorderPlugins}
                  dragging={dragKind === 'plugin' && dragId === provider.id}
                  dropEdge={
                    dragKind === 'plugin' && dropTarget?.id === provider.id
                      ? dropTarget.after
                        ? 'after'
                        : 'before'
                      : null
                  }
                  onGripPointerDown={(event) => handleGripPointerDown(event, provider.id, 'plugin')}
                />
              ))}
            </div>
          )}
        </>
      )}

      <SubscriptionAccountsSection providers={providers} onChanged={onChanged} />
      <PluginProvidersSection
        onChanged={onChanged}
        onCatalogChange={handleCatalogChange}
        openProviderId={pluginDialogId}
        onCloseOpenProvider={() => setPluginDialogId(null)}
        refreshToken={pluginSyncToken}
      />
    </div>
  )
}
