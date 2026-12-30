import { useMemo, useState } from 'react'
import { Boxes, Plus, Search, X } from 'lucide-react'
import type { PublicProvider } from '@/api/client'
import { ProviderCard } from '@/components/ProviderCard'
import { SubscriptionAccountsSection } from '@/components/SubscriptionAccountsSection'
import styles from './ProvidersView.module.css'

type StatusFilter = 'all' | 'enabled' | 'disabled'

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
}

export function ProvidersView({
  providers,
  onToggle,
  onEdit,
  onAdd,
  onChanged,
}: ProvidersViewProps) {
  const [query, setQuery] = useState('')
  const [status, setStatus] = useState<StatusFilter>('all')

  const counts = useMemo<Record<StatusFilter, number>>(
    () => ({
      all: providers.length,
      enabled: providers.filter((provider) => provider.enabled).length,
      disabled: providers.filter((provider) => !provider.enabled).length,
    }),
    [providers],
  )

  const totalModels = useMemo(
    () => providers.reduce((sum, provider) => sum + provider.models, 0),
    [providers],
  )

  const filtered = useMemo(() => {
    const keyword = query.trim().toLowerCase()
    return providers.filter((provider) => {
      if (status === 'enabled' && !provider.enabled) return false
      if (status === 'disabled' && provider.enabled) return false
      if (!keyword) return true
      const haystack = [provider.name, provider.baseUrl, ...provider.modelNames]
        .join('\n')
        .toLowerCase()
      return haystack.includes(keyword)
    })
  }, [providers, query, status])

  const clearFilters = () => {
    setQuery('')
    setStatus('all')
  }

  return (
    <div className={styles.wrap}>
      {providers.length === 0 ? (
        <div className={styles.emptyList}>
          <span className={styles.emptyIcon} aria-hidden="true">
            <Boxes size={18} strokeWidth={1.7} />
          </span>
          <div className={styles.emptyText}>
            <strong>还没有配置供应商</strong>
            <span>添加自定义 API 供应商，或在下方选择订阅账号 OAuth 登录。</span>
          </div>
          <button type="button" className={styles.emptyAdd} onClick={onAdd}>
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            添加供应商
          </button>
        </div>
      ) : (
        <>
          <div className={styles.toolbar}>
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

            <div className={styles.filters} role="group" aria-label="按状态筛选">
              {FILTERS.map((filter) => {
                const active = status === filter.value
                return (
                  <button
                    key={filter.value}
                    type="button"
                    className={
                      active ? `${styles.filterBtn} ${styles.filterActive}` : styles.filterBtn
                    }
                    aria-pressed={active}
                    onClick={() => setStatus(filter.value)}
                  >
                    {filter.label}
                    <span className={styles.filterCount}>{counts[filter.value]}</span>
                  </button>
                )
              })}
            </div>

            <div className={styles.summary}>
              共 {providers.length} 个供应商 · {totalModels} 个模型
            </div>
          </div>

          {filtered.length === 0 ? (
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
                />
              ))}
            </div>
          )}
        </>
      )}

      <SubscriptionAccountsSection providers={providers} onChanged={onChanged} />
    </div>
  )
}