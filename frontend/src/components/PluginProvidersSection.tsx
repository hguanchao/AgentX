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
  checkinPluginProvider,
  fetchPluginProviders,
  refreshPluginProviders,
  signOutPluginProvider,
  type PluginProviderInfo,
  type PluginProvidersCatalog,
} from '@/api/client'
import { PluginIcon } from '@/components/PluginIcon'
import { PluginProviderDialog } from '@/components/PluginProviderDialog'
import { PluginSignInDialog } from '@/components/PluginSignInDialog'
import { Button, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import { pluginSpecPackage, providerIconValue } from '@/utils/pluginIcons'
import {
  clearPluginProviderUsageCache,
  notifyCatalogCheckin,
  providerSignInExpired,
} from '@/utils/pluginProvider'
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
  const { showToast } = useToast()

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
  const warming = Boolean(catalog?.refreshing)
  useEffect(() => {
    if (state !== 'starting' && state !== 'unloaded' && !warming) return
    const timer = window.setInterval(() => {
      void load(true)
    }, 1200)
    return () => window.clearInterval(timer)
  }, [state, warming, load])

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

  // 打开供应商弹窗时同步一次目录，避免跨天或后台运行后仍显示昨天的签到状态。
  useEffect(() => {
    if (!activeProviderId) return
    void load(true)
    const timer = window.setInterval(() => {
      if (!document.hidden) void load(true)
    }, 60_000)
    return () => window.clearInterval(timer)
  }, [activeProviderId, load])

  // 窗口从后台恢复时同步一次目录（例如隔夜后回到桌面端）。
  useEffect(() => {
    const onVisibility = () => {
      if (!document.hidden) void load(true)
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => document.removeEventListener('visibilitychange', onVisibility)
  }, [load])

  // 应用内领取页关闭后，重新检查该账号今日领取状态并同步目录。
  useEffect(() => {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return
    let disposed = false
    let unlisten: (() => void) | undefined
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<{ provider?: string; accountKey?: string }>('provider-claim-closed', (event) => {
          if (disposed) return
          const providerId = typeof event.payload?.provider === 'string' ? event.payload.provider : ''
          const accountKey =
            typeof event.payload?.accountKey === 'string' ? event.payload.accountKey : ''
          if (!providerId) return
          void (async () => {
            try {
              const next = await checkinPluginProvider(providerId, accountKey || undefined)
              if (disposed) return
              applyCatalog(next)
              clearPluginProviderUsageCache(providerId, accountKey || undefined)
              const updated = next.providers.find((item) => item.id === providerId)
              const account = updated?.accounts.find((item) => item.key === accountKey)
              if (account?.checkinRecord) {
                notifyCatalogCheckin(
                  showToast,
                  updated?.name ?? '供应商',
                  account.checkinRecord,
                  true,
                  providerId,
                )
              }
            } catch (err) {
              console.warn('刷新今日领取状态失败', err)
            }
          })()
        }),
      )
      .then((fn) => {
        if (disposed) fn()
        else unlisten = fn
      })
      .catch(() => undefined)
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [applyCatalog, showToast])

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
        clearPluginProviderUsageCache(provider.id, accountKey)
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
      clearPluginProviderUsageCache(provider.id)
      setProviderUsageSeed((value) => value + 1)
      showToast('success', `已登录 ${provider.name}，已加入上方供应商列表`)
    },
    [applyCatalog, onChanged, showToast],
  )

  const dialogs = (
    <>
      <PluginSignInDialog
        target={signInTarget}
        onClose={closeSignIn}
        onSignedIn={(provider) => void handleSignedIn(provider)}
      />
      <PluginProviderDialog
        provider={activeProvider}
        open={Boolean(activeProvider)}
        onClose={closeProviderDialog}
        onCatalog={applyCatalog}
        onChanged={onChanged}
        onAddAccount={(provider) => setSignInTarget(provider)}
        usageRefreshSeed={providerUsageSeed}
      />
    </>
  )

  if (state === 'ready' && providers.length > 0 && pendingProviders.length === 0) {
    return dialogs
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
            内置 WorkBuddy AI、WorkBuddy、QwenWork、QwenWork Intl、华为云码、商汤小浣熊、商汤日日新、ZCode、Muse；这里只展示尚未登录的供应商，登录后会加入上方供应商列表，账号、模型与启停统一在上方卡片中管理。
          </p>
        </div>
        <div className={styles.headRight}>
          {pendingProviders.length > 0 ? (
            <span className={styles.headStats}>{pendingProviders.length} 个待登录</span>
          ) : null}
          <Button
            type="button"
             variant="secondary" size="xs"
            onClick={() => void handleRefreshAll()}
            disabled={refreshing !== null || warming || state === 'starting'}
          >
            <RefreshCw
              size={12}
              strokeWidth={1.9}
              className={refreshing === 'all' || warming ? styles.spin : undefined}
              aria-hidden="true"
            />
            刷新
          </Button>
        </div>
      </div>

      {loading && !catalog ? (
        <div className={styles.loadingBox}>正在读取订阅供应商…</div>
      ) : loadError && !catalog ? (
        <div className={styles.errorBox} role="alert">
          <TriangleAlert size={14} strokeWidth={1.9} aria-hidden="true" />
          <span>读取订阅供应商失败：{loadError}</span>
          <Button
            type="button"
             variant="secondary" size="xs"
            onClick={() => {
              setLoading(true)
              void load()
            }}
          >
            重试
          </Button>
        </div>
      ) : (state === 'starting' || state === 'unloaded') && providers.length === 0 ? (
        <div className={styles.loadingBox}>
          <LoaderCircle size={15} className={styles.spin} aria-hidden="true" />
          <span>正在加载订阅供应商，请稍候</span>
        </div>
      ) : state === 'error' ? (
        <div className={styles.errorBox} role="alert">
          <TriangleAlert size={14} strokeWidth={1.9} aria-hidden="true" />
          <div className={styles.errorText}>
            <span>加载订阅供应商失败：{catalog?.error ?? '未知错误'}</span>
            <Button
              type="button"
               variant="secondary" size="xs"
              onClick={() => void handleRefreshAll()}
              disabled={refreshing !== null || warming}
            >
              {refreshing === 'all' ? (
                <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
              ) : (
                <RefreshCw size={12} strokeWidth={1.9} aria-hidden="true" />
              )}
              重试
            </Button>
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
                          icon={providerIconValue(provider)}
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
                          <Button
                            type="button"
                             variant="secondary" size="xs"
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
                          </Button>
                        ) : null}
                        {provider.methods.length > 0 ? (
                          <Button
                            type="button"
                             variant="soft" size="xs"
                            onClick={() => setSignInTarget(provider)}
                          >
                            <LogIn size={13} strokeWidth={2} aria-hidden="true" />
                            {provider.signedIn ? '添加账号' : '登录'}
                          </Button>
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
                              <Button
                                type="button"
                                 variant="danger-soft" size="xs"
                                onClick={() => void handleSignOut(provider, account.key, account.label || account.key)}
                                disabled={signingOut !== null}
                              >
                                {signingOut === busyKey ? (
                                  <LoaderCircle size={12} className={styles.spin} aria-hidden="true" />
                                ) : (
                                  <LogOut size={12} strokeWidth={1.9} aria-hidden="true" />
                                )}
                                退出
                              </Button>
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

      {dialogs}
    </section>
  )
}

