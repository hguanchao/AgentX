import { useCallback, useEffect, useRef, useState } from 'react'
import {
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  ShieldCheck,
  TriangleAlert,
} from 'lucide-react'
import {
  cancelPluginSignIn,
  completePluginSignIn,
  pluginSignInStatus,
  promptPluginSignIn,
  startPluginSignIn,
  submitPluginApiKey,
  validatePluginSignIn,
  type PluginPromptField,
  type PluginProviderInfo,
  type PluginProviderMethod,
  type PluginSignInAuthorize,
} from '@/api/client'
import { openExternalUrl } from '@/api/http'
import { CopyButton } from '@/components/CopyButton'
import { Button, Dialog, DialogBody, DialogFooter, DialogHeader, Input } from '@/ui'
import { errorText } from '@/utils/errors'
import { localizeSignInLabel } from '@/utils/pluginProvider'
import styles from './PluginProvidersSection.module.css'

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

function SignInUrlLink({
  url,
  onOpen,
}: {
  url: string
  onOpen: (url: string) => void
}) {
  return (
    <a
      className={styles.authUrl}
      href={url}
      target="_blank"
      rel="noreferrer"
      title={url}
      onClick={(event) => {
        event.preventDefault()
        onOpen(url)
      }}
    >
      {url}
    </a>
  )
}

export function PluginSignInDialog({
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
  const [openError, setOpenError] = useState<string | null>(null)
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
    setOpenError(null)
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

  const openAuthUrl = useCallback((url: string) => {
    setOpenError(null)
    void openExternalUrl(url).catch((err) => {
      setOpenError(errorText(err))
    })
  }, [])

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
    <Dialog open={provider !== null} onOpenChange={handleOpenChange} size="sm">
      <DialogHeader title={title} subtitle={subtitle} />

      <DialogBody className={styles.modalBody}>
            {openError ? (
              <div className={styles.inlineError} role="alert">
                <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
                <span>{openError}</span>
              </div>
            ) : null}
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
                  <Input size="md"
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
                    <Input size="md"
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
                    <Button
                      type="button"
                       variant="ghost" size="xs" iconOnly
                      onClick={() => setStep({ ...step, reveal: !step.reveal })}
                      aria-label={step.reveal ? '隐藏 API Key' : '显示 API Key'}
                    >
                      {step.reveal ? (
                        <EyeOff size={14} strokeWidth={1.8} aria-hidden="true" />
                      ) : (
                        <Eye size={14} strokeWidth={1.8} aria-hidden="true" />
                      )}
                    </Button>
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
                  <>
                    <div className={styles.urlRow}>
                      <a
                        className={styles.urlLink}
                        href={step.auth.url}
                        target="_blank"
                        rel="noreferrer"
                        title={step.auth.url}
                        onClick={(event) => {
                          event.preventDefault()
                          openAuthUrl(step.auth.url)
                        }}
                      >
                        <ExternalLink size={13} strokeWidth={1.8} aria-hidden="true" />
                        打开授权页面
                      </a>
                      <CopyButton value={step.auth.url} label="复制链接" />
                    </div>
                    <SignInUrlLink url={step.auth.url} onOpen={openAuthUrl} />
                  </>
                ) : null}
                {step.auth.instructions ? (
                  <p className={styles.instructions}>{step.auth.instructions}</p>
                ) : (
                  <p className={styles.modalHint}>在浏览器完成授权后，将页面显示的授权码粘贴到下方。</p>
                )}
                <Input size="md"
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
                  <>
                    <div className={styles.urlRow}>
                      <a
                        className={styles.urlLink}
                        href={step.auth.url}
                        target="_blank"
                        rel="noreferrer"
                        title={step.auth.url}
                        onClick={(event) => {
                          event.preventDefault()
                          openAuthUrl(step.auth.url)
                        }}
                      >
                        <ExternalLink size={13} strokeWidth={1.8} aria-hidden="true" />
                        打开授权页面
                      </a>
                      <CopyButton value={step.auth.url} label="复制链接" />
                    </div>
                    <SignInUrlLink url={step.auth.url} onOpen={openAuthUrl} />
                  </>
                ) : step.auth.instructions ? (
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
          </DialogBody>

          <DialogFooter>
            <div className={styles.modalFootLeft}>
              {showBack ? (
                <Button
                  variant="secondary"
                  onClick={() => {
                    runRef.current += 1
                    setStep({ kind: 'methods', error: null })
                  }}
                >
                  上一步
                </Button>
              ) : null}
              {step?.kind === 'oauth-wait' && step.error ? (
                <Button variant="secondary" onClick={retryFromError}>
                  重新登录
                </Button>
              ) : null}
            </div>
            <div className={styles.modalFootRight}>
              <Button
                variant="secondary"
                onClick={() => {
                  cancelActive()
                  onClose()
                }}
              >
                取消
              </Button>
              {step?.kind === 'prompt' ? (
                <Button
                  variant="primary"
                  onClick={() => void submitPrompt()}
                  disabled={step.validating}
                >
                  {step.validating ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  继续
                </Button>
              ) : step?.kind === 'apikey' ? (
                <Button
                  variant="primary"
                  onClick={() => void submitApiKey()}
                  disabled={step.submitting}
                >
                  {step.submitting ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  登录
                </Button>
              ) : step?.kind === 'oauth-code' ? (
                <Button
                  variant="primary"
                  onClick={() => void submitOAuthCode()}
                  disabled={step.submitting}
                >
                  {step.submitting ? (
                    <LoaderCircle size={13} className={styles.spin} aria-hidden="true" />
                  ) : null}
                  完成登录
                </Button>
              ) : null}
            </div>
          </DialogFooter>
    </Dialog>
  )
}
