import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  LoaderCircle,
  LogIn,
  LogOut,
  Plug,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  UserRound,
} from 'lucide-react'
import {
  fetchPluginProviders,
  refreshPluginProviders,
  signOutPluginProvider,
  type PluginProviderInfo,
  type PluginProvidersCatalog,
} from '@/api/client'
import { PluginIcon } from '@/components/PluginIcon'
import { PluginProviderDialog } from '@/components/PluginProviderDialog'
import { PluginSignInDialog } from '@/components/PluginSignInDialog'
import { useToast } from '@/components/Toast'
import { errorText } from '@/utils/errors'
import { loadMarketPluginIcons, pluginSpecPackage, providerIconValue } from '@/utils/pluginIcons'
import { providerSignInExpired } from '@/utils/pluginProvider'
import styles from './PluginProvidersSection.module.css'

interface PluginProvidersSectionProps {
  onChanged?: () => Promise<void> | void
  /** 把最新的插件供应商目录同步给父组件（供应商页顶部列表需要显示已登录的插件供应商）。 */
  onCatalogChange?: (catalog: PluginProvidersCatalog) => void
  /** 从上方供应商列表点击插件供应商时，直接打开该供应商的预览编辑弹窗。 */
  openProviderId?: string | null
  onCloseOpenProvider?: () => void
  /** 上方列表修改启停或排序后递增，触发重新读取目录保持上下两处状态一致。 */
  refreshToken?: number
}

export function PluginProvidersSection({
  onChanged,
  onCatalogChange,
  openProviderId = null,
  onCloseOpenProvider,
  refreshToken,
}: PluginProvidersSectionProps) {
  const [catalog, setCatalog] = useState<PluginProvidersCatalog | null>(null)
  const [loading, setLoading] = useState(true)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [refreshing, setRefreshing] = useState<string | null>(null)
  const [signingOut, setSigningOut] = useState<string | null>(null)
  const [signInTarget, setSignInTarget] = useState<PluginProviderInfo | null>(null)
  const [dialogProviderId, setDialogProviderId] = useState<string | null>(null)
  const [providerUsageSeed, setProviderUsageSeed] = useState(0)
  const [marketIcons, setMarketIcons] = useState<Record<string, string>>({})
  const { showToast } = useToast()

  // 市场里同包名插件的图标（如 ZCode、WorkBuddy）作为供应商卡片的 logo 回退。
  useEffect(() => {
    let cancelled = false
    loadMarketPluginIcons()
      .then((map) => {
        if (!cancelled) setMarketIcons(map)
      })
      .catch(() => {
        // 市场暂不可用时仅使用插件自带的 icon 或默认图标。
      })
    return () => {
      cancelled = true
    }
  }, [])

  const applyCatalog = useCallback(
    (next: PluginProvidersCatalog) => {
      setCatalog(next)
      setLoadError(null)
      setLoading(false)
      onCatalogChange?.(next)
    },
    [onCatalogChange],
  )

  const load = useCallback(
    async (silent = false) => {
      try {
        const next = await fetchPluginProviders()
        applyCatalog(next)
      } catch (err) {
        if (!silent) {
          setLoadError(errorText(err))
          setLoading(false)
        }
      }
    },
    [applyCatalog],
  )

  useEffect(() => {
    void load()
  }, [load])

  const refreshTokenRef = useRef(refreshToken ?? 0)
  useEffect(() => {
    if (refreshToken === undefined || refreshToken === refreshTokenRef.current) return
    refreshTokenRef.current = refreshToken
    void load(true)
  }, [load, refreshToken])

  const state = catalog?.state ?? 'unloaded'
  useEffect(() => {
    if (state !== 'starting' && state !== 'unloaded') return
    const timer = window.setInterval(() => {
      void load(true)
    }, 1200)
    return () => window.clearInterval(timer)
  }, [state, load])

  const providers = catalog?.providers ?? []
  // 已登录的订阅供应商统一在上方供应商列表中管理账号、模型与启停，这里只保留尚未登录的登录入口。
  const pendingProviders = useMemo(
    () => providers.filter((provider) => !provider.signedIn || provider.accounts.length === 0),
    [providers],
  )
  const activeProviderId = openProviderId ?? dialogProviderId
  const activeProvider = activeProviderId
    ? (providers.find((provider) => provider.id === activeProviderId) ?? null)
    : null
  const closeProviderDialog = useCallback(() => {
    setDialogProviderId(null)
    onCloseOpenProvider?.()
  }, [onCloseOpenProvider])
  const openProviderDialog = useCallback((provider: PluginProviderInfo) => {
    setDialogProviderId(provider.id)
  }, [])

  const handleRefreshAll = useCallback(async () => {
    if (refreshing) return
    setRefreshing('all')
    try {
      const next = await refreshPluginProviders()
      applyCatalog(next)
      if (next.state === 'error') {
        showToast('error', `刷新订阅供应商失败：${next.error ?? '未知错误'}`)
      } else {
        showToast('success', `已刷新订阅供应商，共 ${next.providers.length} 个供应商`)
      }
    } catch (err) {
      showToast('error', `刷新订阅供应商失败：${errorText(err)}`)
      void load(true)
    } finally {
      setRefreshing(null)
    }
  }, [applyCatalog, load, refreshing, showToast])

  const handleRefreshProvider = useCallback(
    async (provider: PluginProviderInfo) => {
      if (refreshing) return
      setRefreshing(provider.id)
      try {
        const next = await refreshPluginProviders(provider.id)
        applyCatalog(next)
        const updated = next.providers.find((item) => item.id === provider.id)
        if (next.state === 'error') {
          showToast('error', `刷新 ${provider.name} 的模型列表失败：${next.error ?? '未知错误'}`)
        } else {
          showToast(
            'success',
            `已刷新 ${provider.name} 的模型列表，共 ${updated?.models.length ?? 0} 个模型`,
          )
        }
      } catch (err) {
        showToast('error', `刷新 ${provider.name} 的模型列表失败：${errorText(err)}`)
      } finally {
        setRefreshing(null)
      }
    },
    [applyCatalog, refreshing, showToast],
  )

  const handleSignOut = useCallback(
    async (provider: PluginProviderInfo, accountKey: string, accountLabel: string) => {
      const busyKey = `${provider.id}:${accountKey}`
      if (signingOut) return
      setSigningOut(busyKey)
      try {
        const next = await signOutPluginProvider(provider.id, accountKey)
        applyCatalog(next)
        if (next.state === 'error') {
          showToast('error', `退出 ${provider.name} 账号失败：${next.error ?? '未知错误'}`)
        } else {
          showToast('success', `已退出 ${provider.name} 的账号 ${accountLabel}`)
        }
      } catch (err) {
        showToast('error', `退出 ${provider.name} 账号失败：${errorText(err)}`)
      } finally {
        setSigningOut(null)
      }
    },
    [applyCatalog, showToast, signingOut],
  )

  const closeSignIn = useCallback(() => setSignInTarget(null), [])

  const handleSignedIn = useCallback(
    async (provider: PluginProviderInfo) => {
      try {
        const next = await fetchPluginProviders()
        applyCatalog(next)
      } catch {
        // The catalog refreshes again when the page is reopened.
      }
      await onChanged?.()
      setProviderUsageSeed((value) => value + 1)
      showToast('success', `已登录 ${provider.name}，已加入上方供应商列表`)
    },
    [applyCatalog, onChanged, showToast],
  )

  if (state === 'ready' && providers.length > 0 && pendingProviders.length === 0) {
    return null
  }

  return (
    <section className={styles.section}>
      <div className={styles.head}>
        <div className={styles.headText}>
          <div className={styles.titleRow}>
            <Plug size={15} strokeWidth={1.9} aria-hidden="true" />
            <h2 className={styles.title}>登录订阅供应商</h2>
          </div>
          <p className={styles.sub}>
            内置 WorkBuddy AI、WorkBuddy、QwenWork、QwenWork Intl、华为云码、商汤小浣熊、商汤日日新；这里只展示尚未登录的供应商，登录后会加入上方供应商列表，账号、模型与启停统一在上方卡片中管理。
          </p>
        </div>
        <div className={styles.headRight}>
          {pendingProviders.length > 0 ? (
            <span className={styles.headStats}>{pendingProviders.length} 个待登录</span>
          ) : null}
          <button
            type="button"
            className={styles.ghostBtn}
            onClick={() => void handleRefreshAll()}
            disabled={refreshing !== null || state === 'starting'}
          >
            <RefreshCw
              size={12}
              strokeWidth={1.9}
              className={refreshing === 'all' ? styles.spin : undefined}
              aria-hidden="true"
            />
            刷新
          </button>
        </div>
      </div>

      {loading && !catalog ? (
        <div className={styles.loadingBox}>正在读取订阅供应商…</div>
      ) : loadError && !catalog ? (
        <div className={styles.errorBox} role="alert">
          <TriangleAlert size={14} strokeWidth={1.9} aria-hidden="true" />
          <span>读取订阅供应商失败：{loadError}</span>
          <button
            type="button"
            className={styles.ghostBtn}
            onClick={() => {
              setLoading(true)
              void load()
            }}
          >
            重试
          </button>
        </div>
      ) : state === 'starting' || state === 'unloaded' ? (
        <div className={styles.loadingBox}>
          <LoaderCircle size={15} className={styles.spin} aria-hidden="true" />
          <span>正在加载订阅供应商…首次运行需要准备 Node 运行时，请稍候</span>
        </div>
      ) : state === 'error' ? (
        <div className={styles.errorBox} role="alert">
          <TriangleAlert size={14} strokeWidth={1.9} aria-hidden="true" />
          <div className={styles.errorText}>
            <span>加载订阅供应商失败：{catalog?.error ?? '未知错误'}</span>
            <button
              type="button"
              className={styles.ghostBtn}
              onClick={() => void handleRefreshAll()}
              disabled={refreshing !== null}
            >
              {refreshing === 'all' ? (
                <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
              ) : (
                <RefreshCw size={12} strokeWidth={1.9} aria-hidden="true" />
              )}
              重试
            </button>
          </div>
        </div>
      ) : (
        <>
          {catalog && catalog.loadErrors.length > 0 ? (
            <div className={styles.warnBox} role="status">
              <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
              <div className={styles.warnList}>
                {catalog.loadErrors.map((item) => (
                  <span key={item.spec}>
                    加载失败（{pluginSpecPackage(item.spec)}）：{item.error}
                  </span>
                ))}
              </div>
            </div>
          ) : null}

          {providers.length === 0 ? (
            <div className={styles.empty}>
              <span className={styles.emptyIcon} aria-hidden="true">
                <Plug size={18} strokeWidth={1.7} />
              </span>
              <div className={styles.emptyText}>
                <strong>暂无可用的订阅供应商</strong>
                <span>点击右上角「刷新」重新加载内置的订阅供应商。</span>
              </div>
            </div>
          ) : (
            <div className={styles.list}>
              {pendingProviders.map((provider) => (
                <article
                  key={provider.id}
                  className={styles.card}
                  data-plugin-provider={provider.id}
                  tabIndex={0}
                  onClick={(event) => {
                    if ((event.target as HTMLElement).closest('button, a, input, label')) return
                    openProviderDialog(provider)
                  }}
                  onKeyDown={(event) => {
                    if (event.target !== event.currentTarget) return
                    if (event.key === 'Enter' || event.key === ' ') {
                      event.preventDefault()
                      openProviderDialog(provider)
                    }
                  }}
                >
                    <div className={styles.cardHead}>
                      <span className={styles.cardIcon} aria-hidden="true">
                        <PluginIcon
                          icon={providerIconValue(provider, marketIcons)}
                          size={15}
                          fallback={<Plug size={15} strokeWidth={1.8} aria-hidden="true" />}
                        />
                      </span>
                      <div className={styles.cardHeading}>
                        <div className={styles.cardTitleRow}>
                          <span className={styles.cardTitle}>{provider.name}</span>
                          <code className={styles.idChip}>{provider.id}</code>
                          {provider.signedIn ? (
                            <span className={styles.signedTag}>
                              <ShieldCheck size={11} strokeWidth={2} aria-hidden="true" />
                              已登录 {provider.accounts.length} 个账号
                            </span>
                          ) : (
                            <span className={styles.unsignedTag}>未登录</span>
                          )}
                        </div>
                        <div className={styles.cardMeta}>
                          {provider.api || provider.website ? (
                            <span
                              className={styles.metaItem}
                              title={provider.api || provider.website}
                            >
                              {provider.api || provider.website}
                            </span>
                          ) : provider.spec ? (
                            <span
                              className={styles.metaItem}
                              title={pluginSpecPackage(provider.spec)}
                            >
                              {pluginSpecPackage(provider.spec)}
                            </span>
                          ) : null}
                        </div>
                      </div>
                      <div className={styles.cardActions}>
                        {provider.signedIn ? (
                          <button
                            type="button"
                            className={styles.ghostBtn}
                            onClick={() => void handleRefreshProvider(provider)}
                            disabled={refreshing !== null}
                          >
                            <RefreshCw
                              size={12}
                              strokeWidth={1.9}
                              className={refreshing === provider.id ? styles.spin : undefined}
                              aria-hidden="true"
                            />
                            刷新模型
                          </button>
                        ) : null}
                        {provider.methods.length > 0 ? (
                          <button
                            type="button"
                            className={styles.loginBtn}
                            onClick={() => setSignInTarget(provider)}
                          >
                            <LogIn size={13} strokeWidth={2} aria-hidden="true" />
                            {provider.signedIn ? '添加账号' : '登录'}
                          </button>
                        ) : null}
                      </div>
                    </div>

                    {provider.accounts.length > 0 ? (
                      <div className={styles.accounts}>
                        {provider.accounts.map((account) => {
                          const busyKey = `${provider.id}:${account.key}`
                          return (
                            <div key={account.key} className={styles.accountRow}>
                              <UserRound size={13} strokeWidth={1.8} aria-hidden="true" />
                              <span className={styles.accountLabel}>{account.label || account.key}</span>
                              {account.lapsed ? (
                                <span className={styles.expiredTag}>登录已过期</span>
                              ) : null}
                              {account.plan ? <span className={styles.accountTag}>{account.plan}</span> : null}
                              {account.accountId && account.accountId !== account.label ? (
                                <span className={styles.accountTag}>{account.accountId}</span>
                              ) : null}
                              {account.key !== account.label && account.key !== account.accountId ? (
                                <code className={styles.accountKey}>{account.key}</code>
                              ) : null}
                              <button
                                type="button"
                                className={`${styles.ghostBtn} ${styles.dangerBtn}`}
                                onClick={() => void handleSignOut(provider, account.key, account.label || account.key)}
                                disabled={signingOut !== null}
                              >
                                {signingOut === busyKey ? (
                                  <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                ) : (
                                  <LogOut size={12} strokeWidth={1.9} aria-hidden="true" />
                                )}
                                退出
                              </button>
                            </div>
                          )
                        })}
                      </div>
                    ) : null}

                    {provider.listError && !providerSignInExpired(provider) ? (
                      <div className={styles.cardWarn} role="status">
                        <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
                        <span>获取模型列表失败：{provider.listError}</span>
                      </div>
                    ) : null}
                  </article>
              ))}
            </div>
          )}
        </>
      )}

      <PluginSignInDialog
        target={signInTarget}
        onClose={closeSignIn}
        onSignedIn={(provider) => void handleSignedIn(provider)}
      />
      <PluginProviderDialog
        provider={activeProvider}
        open={Boolean(activeProvider)}
        marketIcons={marketIcons}
        onClose={closeProviderDialog}
        onCatalog={applyCatalog}
        onChanged={onChanged}
        onAddAccount={(provider) => setSignInTarget(provider)}
        usageRefreshSeed={providerUsageSeed}
      />
    </section>
  )
}

