import { useCallback, useEffect, useRef, useState } from 'react'
import {
  AlertTriangle,
  CheckCircle2,
  Clock3,
  ExternalLink,
  LoaderCircle,
  LogIn,
  ShieldCheck,
} from 'lucide-react'
import {
  cancelSubscriptionLogin,
  completeSubscriptionLogin,
  getSubscriptionLogin,
  refreshAccountQuota,
  startSubscriptionLogin,
  type LoginSession,
  type PublicProvider,
  type SubscriptionKind,
} from '@/api/client'
import { ClaudeLogo, CodexLogo } from '@/components/BrandLogos'
import { Button, Input } from '@/ui'
import { CopyButton } from '@/components/CopyButton'
import { SubscriptionAccountsPanel } from '@/components/SubscriptionAccounts'
import { errorText } from '@/utils/errors'
import { openExternalUrl } from '@/api/http'
import { formatTime } from '@/utils/format'
import styles from './SubscriptionAccountsSection.module.css'

interface SubscriptionAccountsSectionProps {
  providers: PublicProvider[]
  onChanged: () => Promise<void> | void
}

interface OAuthPreset {
  label: string
  protocolLabel: string
  blurb: string
  metaWhenMissing: string
  loginHelp: string
}

const OAUTH_PRESETS: Record<SubscriptionKind, OAuthPreset> = {
  claudeCode: {
    label: 'Claude Code',
    protocolLabel: 'Anthropic 协议',
    blurb: '通过浏览器 OAuth 授权登录 Claude 订阅账号',
    metaWhenMissing: '首次 OAuth 登录成功后自动创建订阅供应商，之后可编辑补充模型',
    loginHelp: '在浏览器中登录 Claude，将页面显示的授权码粘贴到下方。',
  },
  codex: {
    label: 'Codex',
    protocolLabel: 'Responses 协议',
    blurb: '通过设备码登录 ChatGPT / Codex 订阅账号',
    metaWhenMissing: '首次 OAuth 登录成功后自动创建订阅供应商，之后可编辑补充模型',
    loginHelp: '打开验证链接并输入设备码，完成后自动绑定账号。',
  },
}

const KIND_ORDER: SubscriptionKind[] = ['claudeCode', 'codex']

export function SubscriptionAccountsSection({
  providers,
  onChanged,
}: SubscriptionAccountsSectionProps) {
  const [activeKind, setActiveKind] = useState<SubscriptionKind | null>(null)
  const [session, setSession] = useState<LoginSession | null>(null)
  const [code, setCode] = useState('')
  const [startingKind, setStartingKind] = useState<SubscriptionKind | null>(null)
  const [completing, setCompleting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<{ kind: SubscriptionKind; text: string } | null>(null)
  const sessionRef = useRef<LoginSession | null>(null)
  sessionRef.current = session

  // Cancel a still-waiting login when leaving the page.
  useEffect(
    () => () => {
      const active = sessionRef.current
      if (active?.state === 'waiting') {
        void cancelSubscriptionLogin(active.sessionId).catch(() => {})
      }
    },
    [],
  )

  useEffect(() => {
    if (!notice) return
    const timer = window.setTimeout(() => setNotice(null), 5000)
    return () => window.clearTimeout(timer)
  }, [notice])

  const applyResult = useCallback(
    async (next: LoginSession) => {
      if (next.state === 'done') {
        setSession(null)
        setActiveKind(null)
        setCode('')
        setError(null)
        const label = next.account?.label?.trim()
        setNotice({
          kind: next.kind,
          text: label ? `账号「${label}」已绑定` : '订阅账号已绑定',
        })
        await onChanged()
        if (next.account && next.providerId) {
          try {
            await refreshAccountQuota(next.providerId, next.account.id)
            await onChanged()
          } catch {
            // Sign-in succeeded; quota is best-effort and can be retried in the account panel.
          }
        }
        return
      }
      if (next.state === 'failed') {
        setSession(next)
        setError(next.error ?? '登录失败，请重新登录')
        return
      }
      if (next.state === 'canceled') {
        setSession(null)
        setActiveKind(null)
        setCode('')
        setError(null)
        return
      }
      setSession(next)
    },
    [onChanged],
  )

  // Codex device-code flows finish in the background; poll the session.
  useEffect(() => {
    if (!session || session.state !== 'waiting' || session.kind !== 'codex') return
    let stopped = false
    const delay = Math.max(1200, (session.intervalSecs ?? 2) * 1000)
    const tick = async () => {
      try {
        const next = await getSubscriptionLogin(session.sessionId)
        if (!stopped && next.state !== 'waiting') {
          await applyResult(next)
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
  }, [session, applyResult])

  const subscriptionProviders = KIND_ORDER.flatMap((kind) =>
    providers.filter(
      (provider) =>
        provider.authMode === 'subscription' && provider.subscriptionKind === kind,
    ),
  )
  const totalAccounts = subscriptionProviders.reduce(
    (sum, provider) => sum + provider.accounts.length,
    0,
  )

  const handleStart = async (kind: SubscriptionKind) => {
    if (startingKind || completing || session?.state === 'waiting') return
    setActiveKind(kind)
    setStartingKind(kind)
    setError(null)
    setNotice(null)
    setCode('')
    setSession(null)
    try {
      const next = await startSubscriptionLogin(kind)
      setSession(next)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setStartingKind(null)
    }
  }

  const handleComplete = async () => {
    if (!session || session.kind !== 'claudeCode' || session.state !== 'waiting') return
    const trimmed = code.trim()
    if (!trimmed) {
      setError('请输入授权码')
      return
    }
    setCompleting(true)
    setError(null)
    try {
      const next = await completeSubscriptionLogin(session.sessionId, trimmed)
      await applyResult(next)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setCompleting(false)
    }
  }

  const handleCancel = async () => {
    const active = session
    setSession(null)
    setActiveKind(null)
    setCode('')
    setError(null)
    if (active?.state === 'waiting') {
      try {
        await cancelSubscriptionLogin(active.sessionId)
      } catch {
        // Session expires on its own.
      }
    }
  }

  const waiting = session?.state === 'waiting'
  const activePreset = activeKind ? OAUTH_PRESETS[activeKind] : null

  const loginPanel =
    waiting && session && activePreset ? (
      <div className={styles.loginBox} role="status" aria-live="polite">
        <div className={styles.loginHead}>
          <div className={styles.loginHeading}>
            <LoaderCircle size={16} className={styles.spin} aria-hidden="true" />
            <div>
              <strong className={styles.loginTitle}>
                请在浏览器中完成 {activePreset.label} 登录
              </strong>
              <p className={styles.loginSub}>{activePreset.loginHelp}</p>
            </div>
          </div>
          <Button
            type="button"
            size="xs" variant="ghost"
            onClick={() => void handleCancel()}
          >
            取消
          </Button>
        </div>

        {session.verificationUrl ? (
          <div className={styles.urlRow}>
            <div className={styles.urlBox} title={session.verificationUrl}>
              {session.verificationUrl}
            </div>
            <CopyButton value={session.verificationUrl} label="复制链接" />
            <a
              className={styles.reopenLink}
              href={session.verificationUrl}
              target="_blank"
              rel="noreferrer"
              onClick={(event) => {
                event.preventDefault()
                const url = session.verificationUrl
                if (!url) return
                void openExternalUrl(url).catch((err) => {
                  setError(errorText(err))
                })
              }}
            >
              <ExternalLink size={13} aria-hidden="true" />
              重新打开
            </a>
          </div>
        ) : null}

        {activeKind === 'claudeCode' ? (
          <div className={styles.codeRow}>
            <Input
              size="md" className={styles.codeInput}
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
            <Button
              type="button"
              size="md" variant="primary"
              onClick={() => void handleComplete()}
              disabled={completing || !code.trim()}
            >
              {completing ? (
                <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
              ) : null}
              {completing ? '验证中…' : '完成登录'}
            </Button>
          </div>
        ) : (
          <div className={styles.deviceRow}>
            <span className={styles.deviceLabel}>设备码</span>
            <code className={styles.userCode}>{session.userCode ?? '—'}</code>
            {session.userCode ? (
              <CopyButton value={session.userCode} label="复制设备码" />
            ) : null}
            <span className={styles.waitingNote}>
              <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
              等待浏览器确认授权，此区域将自动更新
            </span>
          </div>
        )}

        {error ? (
          <p className={styles.loginError} role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            {error}
          </p>
        ) : null}

        <div className={styles.loginFoot}>
          <span>
            <Clock3 size={12} aria-hidden="true" />
            有效期至 {formatTime(session.expiresAtMs)}
          </span>
          <span className={styles.loginSecure}>
            <ShieldCheck size={12} aria-hidden="true" />
            账号令牌仅在本机加密存储
          </span>
        </div>
      </div>
    ) : null

  const loginErrorPanel =
    activeKind && error && !waiting ? (
      <div className={styles.loginErrorBox} role="alert">
        <AlertTriangle size={14} aria-hidden="true" />
        <span>{error}</span>
        <Button
          type="button"
          size="xs" variant="ghost"
          onClick={() => {
            setActiveKind(null)
            setSession(null)
            setError(null)
          }}
        >
          关闭
        </Button>
      </div>
    ) : null

  return (
    <section className={styles.section} aria-labelledby="subscription-accounts-title">
      <div className={styles.head}>
        <div className={styles.headText}>
          <div className={styles.titleRow}>
            <ShieldCheck size={15} strokeWidth={1.9} aria-hidden="true" />
            <h2 id="subscription-accounts-title" className={styles.title}>
              订阅账号 OAuth 登录
            </h2>
          </div>
          <p className={styles.sub}>
            选择 Claude Code 或 Codex 的订阅账号登录；多个账号按请求轮询，失效或限流时自动切换。
          </p>
        </div>
        {subscriptionProviders.length > 0 ? (
          <span className={styles.headStats}>
            {subscriptionProviders.length} 个订阅供应商 · {totalAccounts} 个账号
          </span>
        ) : null}
      </div>

      <div className={styles.choices}>
        {KIND_ORDER.map((kind) => {
          const preset = OAUTH_PRESETS[kind]
          const matching = providers.filter(
            (provider) =>
              provider.authMode === 'subscription' && provider.subscriptionKind === kind,
          )
          const accounts = matching.flatMap((provider) => provider.accounts)
          const activeAccounts = accounts.filter(
            (account) => account.enabled && account.status === 'active',
          ).length
          const primaryName = matching[0]?.name ?? ''
          const starting = startingKind === kind
          const active = activeKind === kind
          const meta =
            matching.length === 0
              ? preset.metaWhenMissing
              : matching.length > 1
                ? `${matching.length} 个供应商 · ${accounts.length} 个账号，${activeAccounts} 个可用`
                : accounts.length === 0
                  ? `${primaryName} · 尚未登录账号`
                  : `${primaryName} · ${accounts.length} 个账号，${activeAccounts} 个可用`

          return (
            <div
              key={kind}
              className={styles.choice}
              data-kind={kind}
              data-active={active}
            >
              <span className={styles.choiceIcon} aria-hidden="true">
                {kind === 'claudeCode' ? (
                  <ClaudeLogo size={26} />
                ) : (
                  <CodexLogo size={26} />
                )}
              </span>
              <div className={styles.choiceMain}>
                <div className={styles.choiceTitle}>
                  <strong>{preset.label}</strong>
                  <span className={styles.choiceTag}>{preset.protocolLabel}</span>
                </div>
                {active ? null : <p className={styles.choiceBlurb}>{preset.blurb}</p>}
                {active ? null : <span className={styles.choiceMeta}>{meta}</span>}
              </div>
              {active ? null : (
                <Button
                  type="button"
                  className={styles.loginBtn}
                  size="md" variant="soft"
                  onClick={() => void handleStart(kind)}
                  disabled={startingKind !== null || completing || waiting}
                  aria-label={`使用 ${preset.label} 进行 OAuth 登录`}
                >
                  {starting ? (
                    <LoaderCircle size={14} className={styles.spin} aria-hidden="true" />
                  ) : (
                    <LogIn size={14} aria-hidden="true" />
                  )}
                  {starting ? '准备中…' : 'OAuth 登录'}
                </Button>
              )}
              {active ? (
                <>
                  {starting && !loginPanel ? (
                    <div className={styles.preparingRow} role="status">
                      <LoaderCircle size={15} className={styles.spin} aria-hidden="true" />
                      正在准备 OAuth 登录…
                    </div>
                  ) : null}
                  {loginPanel}
                  {loginErrorPanel}
                </>
              ) : null}
            </div>
          )
        })}
      </div>

      {notice ? (
        <div className={styles.notice} role="status">
          <CheckCircle2 size={15} aria-hidden="true" />
          <span>{notice.text}</span>
        </div>
      ) : null}

      {subscriptionProviders.length > 0 ? (
        <div className={styles.panels}>
          {subscriptionProviders.map((provider) => (
            <div
              key={provider.id}
              id={`sub-provider-${provider.id}`}
              className={styles.providerPanel}
            >
              <SubscriptionAccountsPanel provider={provider} onChanged={onChanged} />
            </div>
          ))}
        </div>
      ) : null}
    </section>
  )
}