import { useCallback, useEffect, useMemo, useState } from 'react'
import type { DragEvent } from 'react'
import { Boxes, Plus, Search, X } from 'lucide-react'
import {
  reorderPluginProviders,
  reorderProviders,
  setPluginProviderEnabled,
  type PluginProviderInfo,
  type PluginProvidersCatalog,
  type PublicProvider,
} from '@/api/client'
import { PluginProviderCard } from '@/components/PluginProviderCard'
import { PluginProvidersSection } from '@/components/PluginProvidersSection'
import { ProviderCard } from '@/components/ProviderCard'
import { SubscriptionAccountsSection } from '@/components/SubscriptionAccountsSection'
import { useToast } from '@/components/Toast'
import { errorText } from '@/utils/errors'
import { loadMarketPluginIcons, providerIconValue } from '@/utils/pluginIcons'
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
  onToggle: (id: string) => void
  onEdit: (id: string) => void
  onAdd: () => void
  onChanged: () => Promise<void> | void
  /** 供应商列表是否非空（含已登录的插件供应商），用于标题栏「添加供应商」按钮。 */
  onHasProvidersChange?: (hasAny: boolean) => void
  /** 已登录插件供应商数量同步给侧栏角标，避免角标只统计自定义供应商。 */
  onPluginProviderCountChange?: (count: number) => void
}

export function ProvidersView({
  providers,
  onToggle,
  onEdit,
  onAdd,
  onChanged,
  onHasProvidersChange,
  onPluginProviderCountChange,
}: ProvidersViewProps) {
  const [query, setQuery] = useState('')
  const [status, setStatus] = useState<StatusFilter>('all')
  const [pluginCatalog, setPluginCatalog] = useState<PluginProvidersCatalog | null>(null)
  const [pluginDialogId, setPluginDialogId] = useState<string | null>(null)
  const [marketIcons, setMarketIcons] = useState<Record<string, string>>({})
  const [dragId, setDragId] = useState<string | null>(null)
  const [dragKind, setDragKind] = useState<DragKind | null>(null)
  const [dropTarget, setDropTarget] = useState<{ id: string; after: boolean } | null>(null)
  const [reordering, setReordering] = useState(false)
  const [pluginSyncToken, setPluginSyncToken] = useState(0)
  const { showToast } = useToast()

  useEffect(() => {
    let cancelled = false
    loadMarketPluginIcons()
      .then((map) => {
        if (!cancelled) setMarketIcons(map)
      })
      .catch(() => {
        // 市场图标不可用时回退到插件自带图标或默认标记。
      })
    return () => {
      cancelled = true
    }
  }, [])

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

  const handleDragStart = (event: DragEvent<HTMLElement>, id: string, kind: DragKind) => {
    if (kind === 'provider' && !canReorder) return
    if (kind === 'plugin' && !canReorderPlugins) return
    setDragId(id)
    setDragKind(kind)
    setDropTarget(null)
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('text/plain', id)
  }

  const handleDragOver = (event: DragEvent<HTMLElement>, id: string, kind: DragKind) => {
    if (!dragId || dragKind !== kind || dragId === id) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const rect = event.currentTarget.getBoundingClientRect()
    const after = event.clientY > rect.top + rect.height / 2
    setDropTarget((prev) => (prev?.id === id && prev.after === after ? prev : { id, after }))
  }

  const handleDragLeave = (event: DragEvent<HTMLElement>, id: string) => {
    const related = event.relatedTarget
    if (related instanceof Node && event.currentTarget.contains(related)) return
    setDropTarget((prev) => (prev?.id === id ? null : prev))
  }

  const endDrag = () => {
    setDragId(null)
    setDragKind(null)
    setDropTarget(null)
  }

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

  const handleDrop = async (event: DragEvent<HTMLElement>, targetId: string, kind: DragKind) => {
    event.preventDefault()
    const sourceId = dragId
    const edge = dropTarget?.id === targetId ? dropTarget.after : null
    const matches = dragKind === kind
    endDrag()
    if (!matches || !sourceId || sourceId === targetId) return
    if (kind === 'provider') {
      const ids = providers.map((provider) => provider.id)
      const remaining = computeReorder(ids, sourceId, targetId, edge ?? false)
      if (!remaining) return
      setReordering(true)
      try {
        await reorderProviders(remaining)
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
    const remaining = computeReorder(ids, sourceId, targetId, edge ?? false)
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
          <button type="button" className={styles.emptyAdd} onClick={onAdd}>
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            添加供应商
          </button>
        </div>
      ) : (
        <>
          <div className={styles.toolbar}>
            <div className={styles.filters} role="tablist" aria-label="按状态筛选">
              {FILTERS.map((filter) => {
                const active = status === filter.value
                return (
                  <button
                    key={filter.value}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    className={
                      active ? `${styles.filterBtn} ${styles.filterActive}` : styles.filterBtn
                    }
                    onClick={() => setStatus(filter.value)}
                  >
                    {filter.label}
                    <span className={styles.filterCount}>{counts[filter.value]}</span>
                  </button>
                )
              })}
            </div>

            <div className={styles.toolbarRight}>
              <div className={styles.summary}>
                共 {totalProviders} 个供应商 · {totalModels} 个模型
              </div>
              <div className={styles.searchWrap}>
                <Search size={15} className={styles.searchIcon} aria-hidden="true" />
                <input
                  className={styles.search}
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder="搜索名称、地址或模型"
                  aria-label="搜索供应商"
                  spellCheck={false}
                />
                {query ? (
                  <button
                    type="button"
                    className={styles.clearSearch}
                    onClick={() => setQuery('')}
                    aria-label="清空搜索"
                  >
                    <X size={13} strokeWidth={2} aria-hidden="true" />
                  </button>
                ) : null}
              </div>
            </div>
          </div>

          {filtered.length === 0 && filteredPlugins.length === 0 ? (
            <div className={styles.noMatch}>
              <p className={styles.noMatchTitle}>没有匹配的供应商</p>
              <span className={styles.noMatchHint}>试试调整搜索关键词或筛选条件。</span>
              <button type="button" className={styles.noMatchBtn} onClick={clearFilters}>
                清除筛选
              </button>
            </div>
          ) : (
            <div className={styles.listPanel}>
              {filtered.map((provider, index) => (
                <ProviderCard
                  key={provider.id}
                  provider={provider}
                  index={index}
                  onToggle={onToggle}
                  onEdit={onEdit}
                  reorderEnabled={canReorder}
                  dragging={dragId === provider.id}
                  dropEdge={
                    dropTarget?.id === provider.id
                      ? dropTarget.after
                        ? 'after'
                        : 'before'
                      : null
                  }
                  onDragStart={(event) => handleDragStart(event, provider.id, 'provider')}
                  onDragOver={(event) => handleDragOver(event, provider.id, 'provider')}
                  onDragLeave={(event) => handleDragLeave(event, provider.id)}
                  onDrop={(event) => void handleDrop(event, provider.id, 'provider')}
                  onDragEnd={endDrag}
                />
              ))}
              {filteredPlugins.map((provider, index) => (
                <PluginProviderCard
                  key={`plugin-${provider.id}`}
                  provider={provider}
                  icon={providerIconValue(provider, marketIcons)}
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
                  onDragStart={(event) => handleDragStart(event, provider.id, 'plugin')}
                  onDragOver={(event) => handleDragOver(event, provider.id, 'plugin')}
                  onDragLeave={(event) => handleDragLeave(event, provider.id)}
                  onDrop={(event) => void handleDrop(event, provider.id, 'plugin')}
                  onDragEnd={endDrag}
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
