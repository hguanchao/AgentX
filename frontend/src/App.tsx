import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Copy, Minus, Plus, Square, X } from 'lucide-react'
import { Logo } from '@/components/Logo'
import {
  fetchHealth,
  fetchPreferences,
  fetchProviderBalances,
  fetchProviders,
  fetchSettings,
  fetchUsage,
  setProviderEnabled,
  type PreferencesPayload,
  type ProviderBalance,
  type PublicProvider,
  type SettingsPayload,
  type UsageRange,
  type UsageSummary,
} from '@/api/client'
import { ProviderDialog } from '@/components/ProviderDialog'
import { Sidebar } from '@/components/Sidebar'
import { Button, StateView, Tabs, useToast } from '@/ui'
import { VIEWS, VIEW_SHORTCUT_ORDER } from '@/constants/views'
import { useThemeMode } from '@/theme/useThemeMode'
import type { ViewId } from '@/types'
import { formatHostPort, gatewayRootUrl } from '@/utils/address'
import { errorText } from '@/utils/errors'
import { applyReduceMotion } from '@/utils/motion'
import { AgentsView } from '@/views/AgentsView'
import { FingerprintView } from '@/views/FingerprintView'
import { GatewayView } from '@/views/GatewayView'
import { ProvidersView } from '@/views/ProvidersView'
import { SecurityView } from '@/views/SecurityView'
import { SessionsView } from '@/views/SessionsView'
import { SettingsView } from '@/views/SettingsView'
import { UsageView } from '@/views/UsageView'
import styles from './App.module.css'

const POLL_INTERVAL_MS = 15_000

const USAGE_RANGES: Array<{ value: UsageRange; label: string }> = [
  { value: '24h', label: '24 小时' },
  { value: '7d', label: '7 天' },
  { value: '30d', label: '30 天' },
  { value: 'all', label: '全部' },
]

const VIEW_STORAGE_KEY = 'agentx.activeView'
const USAGE_RANGE_STORAGE_KEY = 'agentx.usageRange'
const SECURITY_RANGE_STORAGE_KEY = 'agentx.securityRange'

function isUsageRange(value: string | null): value is UsageRange {
  return value === '24h' || value === '7d' || value === '30d' || value === 'all'
}

function readStoredView(): ViewId {
  try {
    const stored = window.localStorage.getItem(VIEW_STORAGE_KEY)
    if (stored && stored in VIEWS) return stored as ViewId
  } catch {
    // 本地存储不可用时回退到默认页面。
  }
  return 'providers'
}

function readStoredRange(key: string, fallback: UsageRange): UsageRange {
  try {
    const stored = window.localStorage.getItem(key)
    if (isUsageRange(stored)) return stored
  } catch {
    // 本地存储不可用时使用默认时间范围。
  }
  return fallback
}

function writeStoredValue(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value)
  } catch {
    // 忽略本地存储写入失败。
  }
}

export default function App() {
  const [activeView, setActiveView] = useState<ViewId>(readStoredView)
  const [usageRange, setUsageRange] = useState<UsageRange>(() =>
    readStoredRange(USAGE_RANGE_STORAGE_KEY, '24h'),
  )
  const [securityRange, setSecurityRange] = useState<UsageRange>(() =>
    readStoredRange(SECURITY_RANGE_STORAGE_KEY, '7d'),
  )
  const [settingsFocusSection, setSettingsFocusSection] = useState<string | null>(null)
  const [providers, setProviders] = useState<PublicProvider[]>([])
  const [balances, setBalances] = useState<Record<string, ProviderBalance>>({})
  const [usage, setUsage] = useState<UsageSummary | null>(null)
  const [settingsData, setSettingsData] = useState<SettingsPayload | null>(null)
  const [preferences, setPreferences] = useState<PreferencesPayload | null>(null)
  const [version, setVersion] = useState('')
  const [loading, setLoading] = useState(true)
  const [online, setOnline] = useState(false)
  const [errorMsg, setErrorMsg] = useState<string | null>(null)
  const [providerDialogOpen, setProviderDialogOpen] = useState(false)
  const [editingProvider, setEditingProvider] = useState<PublicProvider | null>(null)
  const [providersViewHasAny, setProvidersViewHasAny] = useState(false)
  const [pluginProviderCount, setPluginProviderCount] = useState(0)
  const [maximized, setMaximized] = useState(false)
  const { mode: themeMode, setMode: setThemeMode } = useThemeMode()
  const { configure: configureToast, showToast } = useToast()

  useEffect(() => {
    writeStoredValue(VIEW_STORAGE_KEY, activeView)
  }, [activeView])

  useEffect(() => {
    writeStoredValue(USAGE_RANGE_STORAGE_KEY, usageRange)
  }, [usageRange])

  useEffect(() => {
    writeStoredValue(SECURITY_RANGE_STORAGE_KEY, securityRange)
  }, [securityRange])

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.shiftKey) return
      if (!event.ctrlKey && !event.metaKey) return
      if (event.key === ',') {
        event.preventDefault()
        setSettingsFocusSection(null)
        setActiveView('settings')
        return
      }
      if (!/^[1-9]$/.test(event.key)) return
      const nextView = VIEW_SHORTCUT_ORDER[Number(event.key) - 1]
      if (!nextView) return
      event.preventDefault()
      if (nextView === 'settings') setSettingsFocusSection(null)
      setActiveView(nextView)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])

  useEffect(() => {
    const title = `${VIEWS[activeView].title} · AgentX`
    document.title = title
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return
    void import('@tauri-apps/api/window')
      .then(({ getCurrentWindow }) => getCurrentWindow().setTitle(title))
      .catch(() => undefined)
  }, [activeView])

  useEffect(() => {
    if (!preferences) return
    configureToast({
      durationMs: preferences.toastDurationMs,
      stickyErrors: preferences.stickyErrorToasts,
    })
  }, [preferences, configureToast])

  useEffect(() => {
    applyReduceMotion(preferences?.reduceMotion ?? 'system')
  }, [preferences?.reduceMotion])

  useEffect(() => {
    if (!preferences || typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) {
      return
    }
    const scale = preferences.uiScale / 100
    void import('@tauri-apps/api/webview')
      .then(({ getCurrentWebview }) => getCurrentWebview().setZoom(scale))
      .catch(() => undefined)
  }, [preferences?.uiScale])

  useEffect(() => {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return
    let active = true
    let unlisten: (() => void) | undefined
    void import('@tauri-apps/api/window')
      .then(async ({ getCurrentWindow }) => {
        const win = getCurrentWindow()
        const sync = async () => {
          try {
            const next = await win.isMaximized()
            if (active) setMaximized(next)
          } catch {
            // Window state is best-effort in browser previews.
          }
        }
        await sync()
        try {
          const off = await win.onResized(() => {
            void sync()
          })
          if (active) unlisten = off
          else off()
        } catch {
          // Ignore missing event permissions in previews.
        }
      })
      .catch(() => undefined)
    return () => {
      active = false
      unlisten?.()
    }
  }, [])

  const handleWindowAction = useCallback(
    async (action: 'minimize' | 'toggleMaximize' | 'close') => {
      if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return
      try {
        const { getCurrentWindow } = await import('@tauri-apps/api/window')
        const win = getCurrentWindow()
        if (action === 'minimize') {
          await win.minimize()
        } else if (action === 'close') {
          await win.close()
        } else {
          await win.toggleMaximize()
          setMaximized(await win.isMaximized())
        }
      } catch {
        // Ignore window action failures in browser previews.
      }
    },
    [],
  )

  const usageRangeRef = useRef(usageRange)
  usageRangeRef.current = usageRange

  const refreshBalances = useCallback(async () => {
    try {
      const next = await fetchProviderBalances()
      setBalances(next.balances)
    } catch {
      // 余额查询失败不影响供应商列表与网关状态
    }
  }, [])

  const refreshAll = useCallback(async () => {
    try {
      const [health, list, usageSummary, settings, prefs] = await Promise.all([
        fetchHealth(),
        fetchProviders(),
        fetchUsage(usageRangeRef.current),
        fetchSettings(),
        fetchPreferences(),
      ])
      setProviders(list)
      setUsage(usageSummary)
      setSettingsData(settings)
      setPreferences(prefs)
      setVersion(health.version)
      setOnline(health.status === 'ok')
      setErrorMsg(null)
      void refreshBalances()
    } catch (err) {
      setOnline(false)
      setErrorMsg(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }, [refreshBalances])

  const refreshPoll = useCallback(async (includeUsage: boolean) => {
    try {
      const [health, list, usageSummary, settings, prefs] = await Promise.all([
        fetchHealth(),
        fetchProviders(),
        includeUsage ? fetchUsage(usageRangeRef.current) : Promise.resolve(null),
        fetchSettings(),
        fetchPreferences(),
      ])
      setProviders(list)
      if (usageSummary) setUsage(usageSummary)
      setSettingsData(settings)
      setPreferences(prefs)
      setVersion(health.version)
      setOnline(health.status === 'ok')
      setErrorMsg(null)
    } catch (err) {
      setOnline(false)
      setErrorMsg(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void refreshAll()
  }, [refreshAll])

  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!document.hidden) void refreshPoll(activeView === 'usage')
    }, POLL_INTERVAL_MS)
    return () => window.clearInterval(timer)
  }, [activeView, refreshPoll])

  // 余额按分钟级刷新；后端缓存命中时不会重复请求中转站。
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!document.hidden) void refreshBalances()
    }, 60_000)
    return () => window.clearInterval(timer)
  }, [refreshBalances])

  // 仅在打开用量页或切换时间范围时刷新用量汇总，后台页面不再反复读取用量日志。
  useEffect(() => {
    if (activeView !== 'usage') return
    let cancelled = false
    fetchUsage(usageRange)
      .then((summary) => {
        if (!cancelled) setUsage(summary)
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [activeView, usageRange])

  const openAddProvider = useCallback(() => {
    setEditingProvider(null)
    setProviderDialogOpen(true)
  }, [])

  const openEditProvider = useCallback(
    (id: string) => {
      const target = providers.find((item) => item.id === id)
      if (!target) return
      setEditingProvider(target)
      setProviderDialogOpen(true)
    },
    [providers],
  )

  const toggleProvider = useCallback(
    async (id: string) => {
      const current = providers.find((provider) => provider.id === id)
      if (!current) return
      const nextEnabled = !current.enabled
      setProviders((prev) =>
        prev.map((provider) =>
          provider.id === id ? { ...provider, enabled: nextEnabled } : provider,
        ),
      )
      try {
        await setProviderEnabled(id, nextEnabled)
        showToast('success', `${current.name} 已${nextEnabled ? '启用' : '停用'}`)
      } catch (err) {
        setProviders((prev) =>
          prev.map((provider) =>
            provider.id === id ? { ...provider, enabled: current.enabled } : provider,
          ),
        )
        showToast(
          'error',
          `${nextEnabled ? '启用' : '停用'} ${current.name} 失败：${errorText(err)}`,
        )
      }
    },
    [providers, showToast],
  )

  useEffect(() => {
    if (!providerDialogOpen || !editingProvider) return
    const fresh = providers.find((item) => item.id === editingProvider.id)
    if (fresh && fresh !== editingProvider) setEditingProvider(fresh)
  }, [providers, providerDialogOpen, editingProvider])

  const meta = VIEWS[activeView]
  const runtimeBind = settingsData?.runtimeBind ?? settingsData?.bind ?? '127.0.0.1'
  const runtimePort = settingsData?.runtimePort ?? settingsData?.port ?? 3426
  const address = formatHostPort(runtimeBind, runtimePort)
  const endpoint = `${gatewayRootUrl(runtimeBind, runtimePort)}/v1`
  const diagnostics = useMemo(() => {
    const enabledCount = providers.filter((provider) => provider.enabled).length
    return [
      `AgentX ${version || 'unknown'}`,
      `Gateway ${endpoint}`,
      `Config ${settingsData?.configPath ?? '-'}`,
      `Data ${settingsData?.dataDir ?? '-'}`,
      `Providers ${providers.length} (enabled ${enabledCount})`,
    ].join('\n')
  }, [version, endpoint, settingsData, providers])

  return (
    <div className={styles.app}>
      <header className={styles.titlebar} data-tauri-drag-region>
        <div className={styles.titlebarBrand} data-tauri-drag-region>
          <Logo className={styles.titlebarLogo} />
          <span>AgentX</span>
        </div>
        <div className={styles.titlebarDrag} data-tauri-drag-region />
        <div className={styles.windowControls}>
          <button
            type="button"
            className={styles.windowBtn}
            aria-label="最小化"
            title="最小化"
            onClick={() => void handleWindowAction('minimize')}
          >
            <Minus size={14} strokeWidth={1.7} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={styles.windowBtn}
            aria-label={maximized ? '还原窗口' : '最大化'}
            title={maximized ? '还原窗口' : '最大化'}
            onClick={() => void handleWindowAction('toggleMaximize')}
          >
            {maximized ? (
              <Copy size={13} strokeWidth={1.6} aria-hidden="true" />
            ) : (
              <Square size={12} strokeWidth={1.7} aria-hidden="true" />
            )}
          </button>
          <button
            type="button"
            className={`${styles.windowBtn} ${styles.windowBtnClose}`}
            aria-label={preferences?.closeBehavior === 'quit' ? '退出 AgentX' : '关闭到托盘'}
            title={preferences?.closeBehavior === 'quit' ? '退出 AgentX' : '关闭到托盘'}
            onClick={() => void handleWindowAction('close')}
          >
            <X size={15} strokeWidth={1.7} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className={styles.shell}>
      <Sidebar
        activeView={activeView}
        onNavigate={(view) => {
          if (view === 'settings') setSettingsFocusSection(null)
          setActiveView(view)
        }}
        online={online}
        address={address}
        providerCount={providers.length + pluginProviderCount}
      />

      <section className={styles.stage}>
        <header className={`anim ${styles.topbar}`}>
          <div className={styles.heading}>
            <h1 className={styles.pageTitle}>{meta.title}</h1>
            <p className={styles.pageSub}>{meta.subtitle}</p>
          </div>

          {activeView === 'providers' && (providers.length > 0 || providersViewHasAny) ? (
            <Button variant="primary" size="lg" className={styles.addBtn} onClick={openAddProvider}>
              <Plus size={15} strokeWidth={2.2} aria-hidden="true" />
              添加供应商
            </Button>
          ) : null}

          {activeView === 'usage' || activeView === 'security' ? (
            <Tabs
              label={activeView === 'usage' ? '用量时间范围' : '安全防护时间范围'}
              value={activeView === 'usage' ? usageRange : securityRange}
              onChange={(value) => {
                if (activeView === 'usage') setUsageRange(value as UsageRange)
                else setSecurityRange(value as UsageRange)
              }}
              options={USAGE_RANGES.map((range) => ({
                value: range.value,
                label: range.label,
              }))}
            />
          ) : null}
        </header>

        {!online && !loading ? (
          <div className={styles.offlineBanner} role="status">
            本地网关未连接（{errorMsg ?? '请确认桌面应用已正常启动'}），界面会自动重试。
          </div>
        ) : null}

        <main className={styles.view} key={activeView}>
          {activeView === 'providers' &&
            (loading && providers.length === 0 ? (
              <StateView
                size="md"
                loading
                title="正在读取供应商配置"
                description="正在连接本地网关并读取供应商与模型列表"
              />
            ) : (
              <ProvidersView
                providers={providers}
                balances={balances}
                onToggle={(id) => void toggleProvider(id)}
                onEdit={openEditProvider}
                onAdd={openAddProvider}
                onChanged={refreshAll}
                onProvidersUpdated={setProviders}
                onHasProvidersChange={setProvidersViewHasAny}
                onPluginProviderCountChange={setPluginProviderCount}
              />
            ))}

          {activeView === 'agents' && (
            <AgentsView providers={providers} onGoProviders={() => setActiveView('providers')} />
          )}

          {activeView === 'gateway' && (
            <GatewayView settings={settingsData} onChanged={refreshAll} />
          )}

          {activeView === 'sessions' && (
            <SessionsView online={online} onGoAgents={() => setActiveView('agents')} />
          )}

          {activeView === 'usage' &&
            (usage ? (
              <UsageView
                summary={usage}
                providers={providers}
                range={usageRange}
                endpoint={endpoint}
              />
            ) : (
              <StateView
              size="md"
              loading
              title="正在读取用量数据"
              description="正在汇总请求记录与 Token 消耗"
            />
            ))}

          {activeView === 'fingerprint' && <FingerprintView providers={providers} />}

          {activeView === 'security' && (
            <SecurityView
              providers={providers}
              range={securityRange}
              onOpenSettings={() => {
                setSettingsFocusSection('security')
                setActiveView('settings')
              }}
            />
          )}

          {activeView === 'settings' && (
            <SettingsView
              themeMode={themeMode}
              onThemeChange={setThemeMode}
              preferences={preferences}
              onPreferencesChange={setPreferences}
              version={version}
              configPath={settingsData?.configPath ?? ''}
              dataDir={settingsData?.dataDir ?? ''}
              gatewayUrl={gatewayRootUrl(runtimeBind, runtimePort)}
              diagnostics={diagnostics}
              onUsageCleared={() => void refreshAll()}
              initialSection={settingsFocusSection}
              onOpenSecurityObservations={() => setActiveView('security')}
            />
          )}
        </main>
      </section>
      </div>

      <ProviderDialog
        open={providerDialogOpen}
        provider={editingProvider}
        existingIds={providers.map((item) => item.id)}
        onClose={() => setProviderDialogOpen(false)}
        onSaved={refreshAll}
      />
    </div>
  )
}
