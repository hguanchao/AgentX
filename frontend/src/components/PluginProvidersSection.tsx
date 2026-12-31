import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import * as Dialog from '@radix-ui/react-dialog'
import {
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  LogIn,
  LogOut,
  Plug,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  UserRound,
  X,
} from 'lucide-react'
import {
  cancelPluginSignIn,
  completePluginSignIn,
  fetchPluginProviders,
  pluginSignInStatus,
  promptPluginSignIn,
  refreshPluginProviders,
  signOutPluginProvider,
  startPluginSignIn,
  submitPluginApiKey,
  validatePluginSignIn,
  type PluginPromptField,
  type PluginProviderInfo,
  type PluginProviderMethod,
  type PluginProvidersCatalog,
  type PluginSignInAuthorize,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { PluginIcon } from '@/components/PluginIcon'
import { PluginProviderDialog } from '@/components/PluginProviderDialog'
import { useToast } from '@/components/Toast'
import { loadMarketPluginIcons, pluginSpecPackage, providerIconValue } from '@/utils/pluginIcons'
import styles from './PluginProvidersSection.module.css'

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

/** 插件登录方式 label 由插件提供、多为英文；常见写法转成中文展示，识别不了的保留原文。 */
function localizeSignInLabel(label: string): string {
  const raw = label.trim()
  if (!raw) return raw
  const patterns: Array<[RegExp, string]> = [
    [/^(.+?) enterprise account \(browser\)$/i, '$1 企业账号（网页）'],
    [/^(.+?) account \(browser\)$/i, '$1 网页账号'],
    [/^(.+?) desktop'?s? sign[- ]?in$/i, '$1 桌面端登录'],
    [/^(.+?) account$/i, '$1 账号'],
    [/^(.+?) API key$/i, '$1 API Key'],
    [/^(.+?) \(browser\)$/i, '$1（网页）'],
  ]
  for (const [pattern, replacement] of patterns) {
    if (pattern.test(raw)) return raw.replace(pattern, replacement)
  }
  return raw
}

interface PluginProvidersSectionProps {
  onChanged?: () => Promise<void> | void
  /** 把最新的插件供应商目录同步给父组件（供应商页顶部列表需要显示已登录的插件供应商）。 */
  onCatalogChange?: (catalog: PluginProvidersCatalog) => void
  /** 从上方供应商列表点击插件供应商时，直接打开该供应商的预览编辑弹窗。 */
  openProviderId?: string | null
  onCloseOpenProvider?: () => void
}

export function PluginProvidersSection({
  onChanged,
  onCatalogChange,
  openProviderId = null,
  onCloseOpenProvider,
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

  const state = catalog?.state ?? 'unloaded'
  useEffect(() => {
    if (state !== 'starting' && state !== 'unloaded') return
    const timer = window.setInterval(() => {
      void load(true)
    }, 1200)
    return () => window.clearInterval(timer)
  }, [state, load])

  const providers = catalog?.providers ?? []
  const accountCount = useMemo(
    () => providers.reduce((sum, provider) => sum + provider.accounts.length, 0),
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

  return (
    <section className={styles.section}>
      <div className={styles.head}>
        <div className={styles.headText}>
          <div className={styles.titleRow}>
            <Plug size={15} strokeWidth={1.9} aria-hidden="true" />
            <h2 className={styles.title}>订阅供应商</h2>
          </div>
          <p className={styles.sub}>
            内置 WorkBuddy AI、WorkBuddy、QwenWork、QwenWork Intl、华为云码、商汤小浣熊、商汤日日新订阅账号登录与模型发现；登录后供应商显示在上方供应商列表，模型以「供应商ID/模型ID」加入对话可选列表。
          </p>
        </div>
        <div className={styles.headRight}>
          {providers.length > 0 ? (
            <span className={styles.headStats}>
              {providers.length} 个供应商 · {accountCount} 个账号
            </span>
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
              {providers.map((provider) => (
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

                    {provider.listError ? (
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

type SignInStep =
  | { kind: 'methods'; error: string | null }
  | { kind: 'busy' }
  | {
      kind: 'prompt'
      method: PluginProviderMethod
      inputs: Record<string, string>
      prompt: PluginPromptField
      answer: string
      error: string | null
      validating: boolean
    }
  | {
      kind: 'apikey'
      method: PluginProviderMethod
      inputs: Record<string, string>
      value: string
      error: string | null
      submitting: boolean
      reveal: boolean
    }
  | {
      kind: 'oauth-code'
      method: PluginProviderMethod
      auth: PluginSignInAuthorize
      code: string
      error: string | null
      submitting: boolean
    }
  | {
      kind: 'oauth-wait'
      method: PluginProviderMethod
      auth: PluginSignInAuthorize
      error: string | null
    }

function PluginSignInDialog({
  target,
  onClose,
  onSignedIn,
}: {
  target: PluginProviderInfo | null
  onClose: () => void
  onSignedIn: (provider: PluginProviderInfo) => void
}) {
  const provider = target
  const [step, setStep] = useState<SignInStep | null>(null)
  const stepRef = useRef<SignInStep | null>(null)
  stepRef.current = step
  const runRef = useRef(0)
  const completedRef = useRef<string | null>(null)

  async function finishInputs(
    prov: PluginProviderInfo,
    method: PluginProviderMethod,
    inputs: Record<string, string>,
    run: number,
  ) {
    if (method.type === 'api') {
      if (runRef.current !== run) return
      setStep({ kind: 'apikey', method, inputs, value: '', error: null, submitting: false, reveal: false })
      return
    }
    setStep({ kind: 'busy' })
    try {
      const auth = await startPluginSignIn(prov.id, method.index, inputs)
      if (runRef.current !== run) {
        if (auth.session && auth.flow !== 'code') void cancelPluginSignIn(auth.session).catch(() => {})
        return
      }
      if (auth.flow === 'code') {
        setStep({ kind: 'oauth-code', method, auth, code: '', error: null, submitting: false })
      } else {
        setStep({ kind: 'oauth-wait', method, auth, error: null })
      }
    } catch (err) {
      if (runRef.current !== run) return
      setStep({ kind: 'methods', error: errorText(err) })
    }
  }

  async function askNext(
    prov: PluginProviderInfo,
    method: PluginProviderMethod,
    inputs: Record<string, string>,
    run: number,
  ) {
    setStep({ kind: 'busy' })
    try {
      const { prompt } = await promptPluginSignIn(prov.id, method.index, inputs)
      if (runRef.current !== run) return
      if (prompt) {
        setStep({
          kind: 'prompt',
          method,
          inputs,
          prompt,
          answer: '',
          error: null,
          validating: false,
        })
      } else {
        await finishInputs(prov, method, inputs, run)
      }
    } catch (err) {
      if (runRef.current !== run) return
      setStep({ kind: 'methods', error: errorText(err) })
    }
  }

  const startMethod = useCallback((prov: PluginProviderInfo, method: PluginProviderMethod) => {
    const run = ++runRef.current
    void askNext(prov, method, {}, run)
  }, [])

  useEffect(() => {
    const run = ++runRef.current
    completedRef.current = null
    if (!target) {
      setStep(null)
      return
    }
    setStep({ kind: 'methods', error: null })
    const [firstMethod] = target.methods
    if (target.methods.length === 1 && firstMethod) {
      void askNext(target, firstMethod, {}, run)
    }
    return () => {
      runRef.current += 1
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target])

  const cancelActive = useCallback(() => {
    const current = stepRef.current
    if (current && (current.kind === 'oauth-wait' || current.kind === 'oauth-code')) {
      const session = current.auth.session
      if (completedRef.current !== session) {
        void cancelPluginSignIn(session).catch(() => {})
      }
    }
  }, [])

  const handleOpenChange = (open: boolean) => {
    if (open) return
    cancelActive()
    onClose()
  }

  const waitSession = step?.kind === 'oauth-wait' ? step.auth.session : null
  useEffect(() => {
    if (!waitSession || !provider) return
    let stopped = false
    const pollOnce = async () => {
      try {
        const status = await pluginSignInStatus(waitSession)
        if (stopped) return
        if (status.status === 'ok') {
          stopped = true
          completedRef.current = waitSession
          onSignedIn(provider)
          onClose()
        } else if (status.status === 'error' || status.status === 'cancelled') {
          stopped = true
          setStep((current) =>
            current?.kind === 'oauth-wait' && current.auth.session === waitSession
              ? { ...current, error: status.error ?? '登录已取消' }
              : current,
          )
        }
      } catch {
        // Transient poll failures keep the wait loop alive.
      }
    }
    void pollOnce()
    const timer = window.setInterval(() => {
      if (!stopped) void pollOnce()
    }, 1200)
    return () => {
      stopped = true
      window.clearInterval(timer)
    }
  }, [waitSession, provider, onSignedIn, onClose])

  const submitPrompt = async () => {
    if (!provider || step?.kind !== 'prompt' || step.validating) return
    const method = step.method
    const prompt = step.prompt
    const value = step.answer.trim()
    const optional = (prompt as { required?: boolean }).required === false
    if (!value && !optional) {
      setStep({ ...step, error: '请填写该项' })
      return
    }
    if (prompt.type !== 'select' && value) {
      setStep({ ...step, validating: true, error: null })
      try {
        const { error } = await validatePluginSignIn(provider.id, method.index, prompt.key, value)
        if (error) {
          setStep((current) =>
            current?.kind === 'prompt' ? { ...current, validating: false, error } : current,
          )
          return
        }
      } catch (err) {
        setStep((current) =>
          current?.kind === 'prompt'
            ? { ...current, validating: false, error: errorText(err) }
            : current,
        )
        return
      }
    }
    const inputs = { ...step.inputs, [prompt.key]: value }
    const run = runRef.current
    await askNext(provider, method, inputs, run)
  }

  const submitApiKey = async () => {
    if (!provider || step?.kind !== 'apikey' || step.submitting) return
    const key = step.value.trim()
    if (!key && !step.method.keyless) {
      setStep({ ...step, error: '请填写 API Key' })
      return
    }
    const method = step.method
    const inputs = step.inputs
    setStep({ ...step, submitting: true, error: null })
    try {
      await submitPluginApiKey(provider.id, method.index, inputs, key)
      onSignedIn(provider)
      onClose()
    } catch (err) {
      setStep((current) =>
        current?.kind === 'apikey'
          ? { ...current, submitting: false, error: errorText(err) }
          : current,
      )
    }
  }

  const submitOAuthCode = async () => {
    if (!provider || step?.kind !== 'oauth-code' || step.submitting) return
    const code = step.code.trim()
    if (!code) {
      setStep({ ...step, error: '请粘贴授权码或回调链接' })
      return
    }
    const auth = step.auth
    setStep({ ...step, submitting: true, error: null })
    try {
      await completePluginSignIn(auth.session, code, provider.id)
      completedRef.current = auth.session
      onSignedIn(provider)
      onClose()
    } catch (err) {
      setStep((current) =>
        current?.kind === 'oauth-code'
          ? { ...current, submitting: false, error: errorText(err) }
          : current,
      )
    }
  }

  const retryFromError = () => {
    if (!provider) return
    setStep({ kind: 'methods', error: null })
    const [firstMethod] = provider.methods
    if (provider.methods.length === 1 && firstMethod) {
      startMethod(provider, firstMethod)
    }
  }

  if (!provider) {
    return null
  }

  const showBack = step?.kind === 'prompt' && provider.methods.length > 1

  let title = `登录 ${provider.name}`
  let subtitle = '选择登录方式'
  if (step?.kind === 'prompt' || step?.kind === 'apikey' || step?.kind === 'oauth-code' || step?.kind === 'oauth-wait') {
    subtitle = localizeSignInLabel(step.method.label)
  } else if (step?.kind === 'busy') {
    subtitle = '正在准备登录'
  }

  return (
    <Dialog.Root open={provider !== null} onOpenChange={handleOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className={styles.backdrop} />
        <Dialog.Content className={styles.modal} aria-describedby={undefined}>
          <div className={styles.modalHead}>
            <div className={styles.modalHeading}>
              <Dialog.Title className={styles.modalTitle}>{title}</Dialog.Title>
              <p className={styles.modalSub}>{subtitle}</p>
            </div>
            <Dialog.Close asChild>
              <button type="button" className={styles.closeBtn} aria-label="关闭">
                <X size={16} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </Dialog.Close>
          </div>

          <div className={styles.modalBody}>
            {step?.kind === 'methods' || step === null ? (
              <>
                {step?.error ? (
                  <div className={styles.inlineError} role="alert">
                    <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{step.error}</span>
                  </div>
                ) : null}
                {provider.methods.length === 0 ? (
                  <p className={styles.modalHint}>该供应商插件未提供可用的登录方式。</p>
                ) : (
                  <div className={styles.methodList}>
                    {provider.methods.map((method) => (
                      <button
                        key={method.index}
                        type="button"
                        className={styles.methodItem}
                        onClick={() => startMethod(provider, method)}
                      >
                        <span className={styles.methodIcon} aria-hidden="true">
                          {method.type === 'api' ? (
                            <KeyRound size={14} strokeWidth={1.8} />
                          ) : (
                            <ShieldCheck size={14} strokeWidth={1.8} />
                          )}
                        </span>
                        <span className={styles.methodLabel} title={method.label || undefined}>
                          {localizeSignInLabel(method.label) || `登录方式 ${method.index + 1}`}
                        </span>
                        <span className={styles.methodTag}>
                          {method.type === 'api' ? 'API Key' : 'OAuth'}
                        </span>
                      </button>
                    ))}
                  </div>
                )}
              </>
            ) : step.kind === 'busy' ? (
              <div className={styles.modalLoading}>
                <LoaderCircle size={16} className={styles.spin} aria-hidden="true" />
                <span>正在准备登录…</span>
              </div>
            ) : step.kind === 'prompt' ? (
              <>
                <p className={styles.question}>{step.prompt.message}</p>
                {step.prompt.type === 'select' && Array.isArray(step.prompt.options) ? (
                  <div className={styles.optionList} role="group" aria-label={step.prompt.message}>
                    {step.prompt.options.map((option) => {
                      const active = step.answer === option.value
                      return (
                        <button
                          key={option.value}
                          type="button"
                          className={
                            active ? `${styles.optionItem} ${styles.optionActive}` : styles.optionItem
                          }
                          aria-pressed={active}
                          onClick={() => setStep({ ...step, answer: option.value, error: null })}
                        >
                          <span className={styles.optionLabel}>{option.label}</span>
                          {option.hint ? <span className={styles.optionHint}>{option.hint}</span> : null}
                        </button>
                      )
                    })}
                  </div>
                ) : (
                  <input
                    className={styles.textInput}
                    value={step.answer}
                    onChange={(event) => setStep({ ...step, answer: event.target.value, error: null })}
                    placeholder={step.prompt.placeholder ?? '请输入'}
                    aria-label={step.prompt.message}
                    autoComplete="off"
                    spellCheck={false}
                    autoFocus
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') {
                        event.preventDefault()
                        void submitPrompt()
                      }
                    }}
                  />
                )}
                {step.error ? (
                  <div className={styles.inlineError} role="alert">
                    <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{step.error}</span>
                  </div>
                ) : null}
              </>
            ) : step.kind === 'apikey' ? (
              <>
                <p className={styles.modalHint}>
                  {step.method.keyless
                    ? '该登录方式无需填写 API Key，直接确认即可。'
                    : '输入 API Key 后将保存到本机的订阅供应商凭据文件，仅用于此供应商。'}
                </p>
                {!step.method.keyless ? (
                  <div className={styles.secretWrap}>
                    <input
                      className={styles.textInput}
                      type={step.reveal ? 'text' : 'password'}
                      value={step.value}
                      onChange={(event) => setStep({ ...step, value: event.target.value, error: null })}
                      placeholder={step.method.placeholder || '粘贴 API Key'}
                      aria-label="API Key"
                      autoComplete="off"
                      spellCheck={false}
                      autoFocus
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') {
                          event.preventDefault()
                          void submitApiKey()
                        }
                      }}
                    />
                    <button
                      type="button"
                      className={styles.revealBtn}
                      onClick={() => setStep({ ...step, reveal: !step.reveal })}
                      aria-label={step.reveal ? '隐藏 API Key' : '显示 API Key'}
                    >
                      {step.reveal ? (
                        <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                      ) : (
                        <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                      )}
                    </button>
                  </div>
                ) : null}
                {step.error ? (
                  <div className={styles.inlineError} role="alert">
                    <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{step.error}</span>
                  </div>
                ) : null}
              </>
            ) : step.kind === 'oauth-code' ? (
              <>
                {step.auth.url ? (
                  <div className={styles.urlRow}>
                    <a
                      className={styles.urlLink}
                      href={step.auth.url}
                      target="_blank"
                      rel="noreferrer"
                      title={step.auth.url}
                    >
                      <ExternalLink size={13} strokeWidth={1.8} aria-hidden="true" />
                      打开授权页面
                    </a>
                    <CopyButton value={step.auth.url} label="复制链接" />
                  </div>
                ) : null}
                {step.auth.instructions ? (
                  <p className={styles.instructions}>{step.auth.instructions}</p>
                ) : (
                  <p className={styles.modalHint}>在浏览器完成授权后，将页面显示的授权码粘贴到下方。</p>
                )}
                <input
                  className={styles.textInput}
                  value={step.code}
                  onChange={(event) => setStep({ ...step, code: event.target.value, error: null })}
                  placeholder="粘贴授权码或回调地址"
                  aria-label="授权码"
                  autoComplete="off"
                  spellCheck={false}
                  autoFocus
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') {
                      event.preventDefault()
                      void submitOAuthCode()
                    }
                  }}
                />
                {step.error ? (
                  <div className={styles.inlineError} role="alert">
                    <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{step.error}</span>
                  </div>
                ) : null}
              </>
            ) : step.kind === 'oauth-wait' ? (
              <>
                {step.auth.url ? (
                  <div className={styles.urlRow}>
                    <a
                      className={styles.urlLink}
                      href={step.auth.url}
                      target="_blank"
                      rel="noreferrer"
                      title={step.auth.url}
                    >
                      <ExternalLink size={13} strokeWidth={1.8} aria-hidden="true" />
                      打开授权页面
                    </a>
                    <CopyButton value={step.auth.url} label="复制链接" />
                  </div>
                ) : null}
                {step.auth.instructions ? (
                  <p className={styles.instructions}>{step.auth.instructions}</p>
                ) : null}
                {step.error ? (
                  <div className={styles.inlineError} role="alert">
                    <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{step.error}</span>
                  </div>
                ) : (
                  <div className={styles.waitRow}>
                    <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
                    <span>等待浏览器完成授权，完成后会自动继续…</span>
                  </div>
                )}
              </>
            ) : null}
          </div>

          <div className={styles.modalFoot}>
            <div className={styles.modalFootLeft}>
              {showBack ? (
                <button
                  type="button"
                  className={styles.ghostBtn}
                  onClick={() => {
                    runRef.current += 1
                    setStep({ kind: 'methods', error: null })
                  }}
                >
                  上一步
                </button>
              ) : null}
              {step?.kind === 'oauth-wait' && step.error ? (
                <button type="button" className={styles.ghostBtn} onClick={retryFromError}>
                  重新登录
                </button>
              ) : null}
            </div>
            <div className={styles.modalFootRight}>
              <button
                type="button"
                className={styles.secondaryBtn}
                onClick={() => {
                  cancelActive()
                  onClose()
                }}
              >
                取消
              </button>
              {step?.kind === 'prompt' ? (
                <button
                  type="button"
                  className={styles.primaryBtn}
                  onClick={() => void submitPrompt()}
                  disabled={step.validating}
                >
                  {step.validating ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  继续
                </button>
              ) : step?.kind === 'apikey' ? (
                <button
                  type="button"
                  className={styles.primaryBtn}
                  onClick={() => void submitApiKey()}
                  disabled={step.submitting}
                >
                  {step.submitting ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  登录
                </button>
              ) : step?.kind === 'oauth-code' ? (
                <button
                  type="button"
                  className={styles.primaryBtn}
                  onClick={() => void submitOAuthCode()}
                  disabled={step.submitting}
                >
                  {step.submitting ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  完成登录
                </button>
              ) : null}
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
