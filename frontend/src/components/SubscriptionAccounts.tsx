import { useCallback, useEffect, useRef, useState } from 'react'
import {
  AlertTriangle,
  CheckCircle2,
  Clock3,
  ExternalLink,
  LoaderCircle,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
  UserRound,
} from 'lucide-react'
import {
  cancelAccountLogin,
  completeAccountLogin,
  deleteAccount,
  getAccountLogin,
  refreshAccountQuota,
  setAccountEnabled,
  startAccountLogin,
  type AccountStatus,
  type LoginSession,
  type PublicAccount,
  type PublicProvider,
  type SubscriptionKind,
} from '@/api/client'
import { CopyButton } from '@/components/CopyButton'
import { Toggle } from '@/components/Toggle'
import styles from './SubscriptionAccounts.module.css'

interface SubscriptionAccountsPanelProps {
  provider: PublicProvider
  onChanged: () => Promise<void> | void
  /** Increment or change this value to start an OAuth login for this provider. */
  autoLoginNonce?: number
}

const STATUS_LABELS: Record<AccountStatus, string> = {
  active: '正常',
  needsReauth: '需重新登录',
  rateLimited: '已限流',
  error: '异常',
}

const KIND_LABELS: Record<SubscriptionKind, string> = {
  claudeCode: 'Claude Code',
  codex: 'Codex',
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function formatTime(ms?: number | null): string {
  if (!ms || ms <= 0) return '未知'
  try {
    return new Intl.DateTimeFormat('zh-CN', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    }).format(new Date(ms))
  } catch {
    return '未知'
  }
}

function formatExpiry(ms: number): string {
  if (!ms) return '有效期未知'
  const delta = ms - Date.now()
  if (delta <= 0) return '令牌已过期，将自动刷新'
  const hours = Math.round(delta / 3_600_000)
  if (hours < 1) return `${Math.max(1, Math.round(delta / 60_000))} 分钟后刷新`
  return `令牌约 ${hours} 小时内有效`
}

function statusClass(status: AccountStatus): string {
  return `${styles.status} ${styles[`status_${status}`]}`
}

export function SubscriptionAccountsPanel({
  provider,
  onChanged,
  autoLoginNonce = 0,
}: SubscriptionAccountsPanelProps) {
  const [login, setLogin] = useState<LoginSession | null>(null)
  const [code, setCode] = useState('')
  const [starting, setStarting] = useState(false)
  const [completing, setCompleting] = useState(false)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [deleteArmedId, setDeleteArmedId] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const loginRef = useRef<LoginSession | null>(null)
  const triggeredNonceRef = useRef(0)
  loginRef.current = login

  useEffect(() => {
    setLogin(null)
    setCode('')
    setError(null)
    setNotice(null)
    setBusyId(null)
    setDeleteArmedId(null)
  }, [provider.id])

  useEffect(
    () => () => {
      const active = loginRef.current
      if (active?.state === 'waiting') {
        void cancelAccountLogin(active.providerId, active.sessionId).catch(() => {})
      }
    },
    [],
  )

  const applyLoginResult = useCallback(
    async (next: LoginSession) => {
      if (next.state === 'done') {
        setLogin(null)
        setCode('')
        setError(null)
        const label = next.account?.label?.trim()
        setNotice(label ? `账号「${label}」已绑定` : '订阅账号已绑定')
        await onChanged()
        if (next.account) {
          try {
            await refreshAccountQuota(provider.id, next.account.id)
            await onChanged()
          } catch {
            // Sign-in succeeded; quota is best-effort and can be retried manually.
          }
        }
        return
      }
      setLogin(next)
      if (next.state === 'failed') {
        setError(next.error ?? '登录失败，请重新登录')
      } else if (next.state === 'canceled') {
        setLogin(null)
      }
    },
    [onChanged, provider.id],
  )

  useEffect(() => {
    if (!login || login.state !== 'waiting' || login.kind !== 'codex') return
    let stopped = false
    const delay = Math.max(1200, (login.intervalSecs ?? 2) * 1000)
    const tick = async () => {
      try {
        const next = await getAccountLogin(provider.id, login.sessionId)
        if (stopped) return
        if (next.state !== 'waiting') {
          await applyLoginResult(next)
        }
      } catch (err) {
        if (!stopped) setError(errorText(err))
      }
    }
    const timer = window.setInterval(() => void tick(), delay)
    return () => {
      stopped = true
      window.clearInterval(timer)
    }
  }, [login, provider.id, applyLoginResult])

  const handleStart = async (accountId?: string) => {
    if (starting || completing || login?.state === 'waiting') return
    setStarting(true)
    setError(null)
    setNotice(null)
    setCode('')
    setDeleteArmedId(null)
    try {
      const session = await startAccountLogin(provider.id, accountId ? { accountId } : {})
      setLogin(session)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setStarting(false)
    }
  }

  // Quick OAuth login from the page-level subscription choice cards.
  useEffect(() => {
    if (!autoLoginNonce || triggeredNonceRef.current === autoLoginNonce) return
    triggeredNonceRef.current = autoLoginNonce
    void handleStart()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoLoginNonce])

  const handleComplete = async () => {
    if (!login || login.kind !== 'claudeCode' || login.state !== 'waiting') return
    const trimmed = code.trim()
    if (!trimmed) {
      setError('请输入授权码')
      return
    }
    setCompleting(true)
    setError(null)
    try {
      const next = await completeAccountLogin(provider.id, login.sessionId, trimmed)
      await applyLoginResult(next)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setCompleting(false)
    }
  }

  const handleCancelLogin = async () => {
    if (!login) return
    const active = login
    setLogin(null)
    setCode('')
    setError(null)
    if (active.state === 'waiting') {
      try {
        await cancelAccountLogin(active.providerId, active.sessionId)
      } catch {
        // Session will expire on its own.
      }
    }
  }

  const runAccountAction = async (key: string, action: () => Promise<void>) => {
    if (busyId) return
    setBusyId(key)
    setError(null)
    setNotice(null)
    try {
      await action()
      await onChanged()
    } catch (err) {
      setError(errorText(err))
      await onChanged()
    } finally {
      setBusyId(null)
    }
  }

  const handleToggle = (account: PublicAccount) => {
    void runAccountAction(`toggle:${account.id}`, async () => {
      await setAccountEnabled(provider.id, account.id, !account.enabled)
    })
  }

  const handleRefreshQuota = (account: PublicAccount) => {
    void runAccountAction(`quota:${account.id}`, async () => {
      await refreshAccountQuota(provider.id, account.id)
      setNotice(`账号「${account.label}」配额已更新`)
    })
  }

  const handleDelete = (account: PublicAccount) => {
    if (deleteArmedId !== account.id) {
      setDeleteArmedId(account.id)
      return
    }
    setDeleteArmedId(null)
    void runAccountAction(`delete:${account.id}`, async () => {
      await deleteAccount(provider.id, account.id)
      setNotice(`账号「${account.label}」已删除`)
    })
  }

  const kind = provider.subscriptionKind
  if (!kind) {
    return <p className={styles.hint}>请先选择订阅类型，再登录订阅账号。</p>
  }

  const accounts = provider.accounts
  const enabledCount = accounts.filter((account) => account.enabled).length
  const activeCount = accounts.filter(
    (account) => account.enabled && account.status === 'active',
  ).length

  return (
    <div className={styles.panel}>
      <div className={styles.head}>
        <div className={styles.headText}>
          <div className={styles.titleRow}>
            <ShieldCheck size={15} strokeWidth={1.8} aria-hidden="true" />
            <span className={styles.title}>{provider.name}</span>
            <span className={styles.count}>
              {KIND_LABELS[kind]} ·{' '}
              {accounts.length > 0
                ? `${activeCount} 可用 / ${accounts.length} 个账号`
                : '尚未登录'}
            </span>
          </div>
          <p className={styles.hint}>
            账号令牌仅在本机加密存储；多个账号按请求轮询，失效或限流时自动切换。
            {accounts.length > 0 ? `（已启用 ${enabledCount} 个）` : ''}
          </p>
        </div>
        <button
          type="button"
          className={styles.addBtn}
          onClick={() => void handleStart()}
          disabled={starting || completing || login?.state === 'waiting'}
        >
          {starting ? (
            <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
          ) : (
            <Plus size={14} aria-hidden="true" />
          )}
          {starting ? '正在发起…' : '添加账号'}
        </button>
      </div>

      {login?.state === 'waiting' ? (
        <div className={styles.loginBox} role="status">
          <div className={styles.loginHead}>
            <span className={styles.loginTitle}>
              {login.kind === 'claudeCode' ? '登录 Claude 订阅账号' : '登录 Codex 订阅账号'}
            </span>
            <span className={styles.loginStep}>
              {login.kind === 'claudeCode' ? '复制授权码' : '输入设备码'}
            </span>
          </div>
          <p className={styles.loginText}>{login.instructions}</p>

          {login.kind === 'codex' && login.userCode ? (
            <div className={styles.codeBox}>
              <span className={styles.codeLabel}>设备码</span>
              <code className={styles.userCode}>{login.userCode}</code>
              <CopyButton value={login.userCode} label="复制设备码" />
            </div>
          ) : null}

          {login.verificationUrl ? (
            <div className={styles.linkRow}>
              <ExternalLink size={13} aria-hidden="true" />
              <a
                className={styles.link}
                href={login.verificationUrl}
                target="_blank"
                rel="noreferrer"
                title={login.verificationUrl}
              >
                {login.kind === 'claudeCode' ? '打开 Claude 授权页面' : '打开 ChatGPT 设备验证页面'}
              </a>
              <CopyButton value={login.verificationUrl} label="复制链接" />
            </div>
          ) : null}

          {login.kind === 'claudeCode' ? (
            <div className={styles.codeForm}>
              <input
                className={styles.input}
                value={code}
                onChange={(event) => setCode(event.target.value)}
                placeholder="粘贴授权码（code#state 或完整回调地址）"
                spellCheck={false}
                autoComplete="off"
                aria-label="Claude 授权码"
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    event.preventDefault()
                    void handleComplete()
                  }
                }}
              />
              <button
                type="button"
                className={styles.primaryBtn}
                onClick={() => void handleComplete()}
                disabled={completing || !code.trim()}
              >
                {completing ? (
                  <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
                ) : null}
                {completing ? '验证中…' : '完成登录'}
              </button>
            </div>
          ) : (
            <div className={styles.waitingRow}>
              <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
              等待浏览器确认授权，请勿关闭窗口
            </div>
          )}

          <div className={styles.loginFoot}>
            <span className={styles.expireHint}>
              <Clock3 size={12} aria-hidden="true" />
              有效期至 {formatTime(login.expiresAtMs)}
            </span>
            <button
              type="button"
              className={styles.textBtn}
              onClick={() => void handleCancelLogin()}
            >
              取消登录
            </button>
          </div>
        </div>
      ) : null}

      {error ? (
        <p className={styles.error} role="alert">
          <AlertTriangle size={14} aria-hidden="true" />
          {error}
        </p>
      ) : null}
      {notice ? (
        <p className={styles.notice} role="status">
          <CheckCircle2 size={14} aria-hidden="true" />
          {notice}
        </p>
      ) : null}

      {accounts.length === 0 ? (
        login?.state === 'waiting' ? null : (
          <div className={styles.empty}>
            <UserRound size={18} strokeWidth={1.6} aria-hidden="true" />
            <div>
              <strong>尚无订阅账号</strong>
              <p>点击「添加账号」，通过 OAuth 登录 {KIND_LABELS[kind]} 订阅。</p>
            </div>
          </div>
        )
      ) : (
        <ul className={styles.list}>
          {accounts.map((account) => {
            const quota = account.quota
            const busy = busyId === `quota:${account.id}` || busyId === `delete:${account.id}`
            return (
              <li key={account.id} className={styles.account} data-enabled={account.enabled}>
                <div className={styles.accountTop}>
                  <span className={styles.avatar} aria-hidden="true">
                    <UserRound size={15} strokeWidth={1.8} />
                  </span>
                  <div className={styles.accountMain}>
                    <div className={styles.accountTitle}>
                      <strong className={styles.accountName}>{account.label}</strong>
                      {!account.enabled ? (
                        <span className={styles.disabledTag}>已停用</span>
                      ) : (
                        <span className={statusClass(account.status)}>
                          {STATUS_LABELS[account.status]}
                        </span>
                      )}
                    </div>
                    <div className={styles.accountMeta}>
                      <span>{KIND_LABELS[account.kind]}</span>
                      {account.plan ? <span>套餐 {account.plan}</span> : null}
                      <span>{formatExpiry(account.expiresAtMs)}</span>
                    </div>
                  </div>
                  <div className={styles.accountToggle}>
                    <Toggle
                      checked={account.enabled}
                      onChange={() => handleToggle(account)}
                      label={`${account.enabled ? '停用' : '启用'}账号 ${account.label}`}
                    />
                  </div>
                </div>

                {account.status !== 'active' && account.lastError ? (
                  <div className={styles.accountError}>
                    <AlertTriangle size={13} aria-hidden="true" />
                    <span>{account.lastError}</span>
                  </div>
                ) : null}

                {quota && quota.windows.length > 0 ? (
                  <div className={styles.quotaGrid}>
                    {quota.windows.map((window) => {
                      const percent = Math.max(0, Math.min(100, window.usedPercent))
                      return (
                        <div key={window.id} className={styles.quotaItem}>
                          <div className={styles.quotaRow}>
                            <span>{window.label}</span>
                            <strong>{Math.round(percent)}%</strong>
                          </div>
                          <div className={styles.quotaTrack} aria-hidden="true">
                            <i style={{ width: `${percent}%` }} />
                          </div>
                          <span className={styles.quotaReset}>
                            {window.resetsAtMs ? `${formatTime(window.resetsAtMs)} 重置` : '重置时间未知'}
                          </span>
                        </div>
                      )
                    })}
                    {quota.creditsBalance ? (
                      <div className={styles.quotaItem}>
                        <div className={styles.quotaRow}>
                          <span>额度余额</span>
                          <strong>{quota.creditsBalance}</strong>
                        </div>
                        <span className={styles.quotaReset}>来自账号配额接口</span>
                      </div>
                    ) : null}
                  </div>
                ) : (
                  <div className={styles.quotaEmpty}>尚未获取配额，点击「刷新配额」查看额度。</div>
                )}

                <div className={styles.accountFoot}>
                  <span className={styles.updated}>配额更新于 {quota ? formatTime(quota.fetchedAtMs) : '—'}</span>
                  <div className={styles.accountActions}>
                    <button
                      type="button"
                      className={styles.ghostBtn}
                      onClick={() => handleRefreshQuota(account)}
                      disabled={busy || !!busyId}
                    >
                      {busyId === `quota:${account.id}` ? (
                        <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                      ) : (
                        <RefreshCw size={13} aria-hidden="true" />
                      )}
                      刷新配额
                    </button>
                    <button
                      type="button"
                      className={styles.ghostBtn}
                      onClick={() => void handleStart(account.id)}
                      disabled={starting || completing || login?.state === 'waiting' || !!busyId}
                    >
                      重新登录
                    </button>
                    <button
                      type="button"
                      className={
                        deleteArmedId === account.id
                          ? `${styles.dangerBtn} ${styles.dangerArmed}`
                          : styles.dangerBtn
                      }
                      onClick={() => handleDelete(account)}
                      disabled={!!busyId}
                    >
                      <Trash2 size={13} aria-hidden="true" />
                      {deleteArmedId === account.id ? '确认删除？' : '删除'}
                    </button>
                  </div>
                </div>
              </li>
            )
          })}
        </ul>
      )}
    </div>
  )
}