import { useEffect, useRef, useState, type ChangeEvent, type ReactNode } from 'react'
import { Download, FolderOpen, ShieldCheck, Trash2, Upload } from 'lucide-react'
import {
  clearUsage,
  exportConfigBackup,
  fetchSecurityConfig,
  importConfigBackup,
  openDirectory,
  previewSecurity,
  updatePreferences,
  updateSecurityConfig,
  type PreferencesPayload,
  type ProxyMode,
  type ReduceMotionMode,
  type SecurityAction,
  type SecurityConfig,
  type SecurityPreviewResult,
  type SecurityRule,
  type UpdatePreferencesInput,
} from '@/api/client'
import { ClaudeLogo, CodexLogo, QoderLogo } from '@/components/BrandLogos'
import { CopyButton } from '@/components/CopyButton'
import { ThemeSwitch } from '@/components/ThemeSwitch'
import { Toggle } from '@/components/Toggle'
import { useToast } from '@/components/Toast'
import type { ThemeMode } from '@/types'
import styles from './SettingsView.module.css'

interface SettingsViewProps {
  themeMode: ThemeMode
  onThemeChange: (mode: ThemeMode) => void
  preferences: PreferencesPayload | null
  onPreferencesChange: (next: PreferencesPayload) => void
  version: string
  configPath: string
  dataDir: string
  diagnostics: string
  onUsageCleared: () => void
}

const FALLBACK_PREFERENCES: PreferencesPayload = {
  closeBehavior: 'tray',
  startMinimized: false,
  toastDurationMs: 4800,
  stickyErrorToasts: false,
  disabledSessionSources: [],
  uiScale: 100,
  reduceMotion: 'system',
  proxyMode: 'system',
  proxyUrl: '',
}

const THEME_DESCRIPTIONS: Record<ThemeMode, string> = {
  system: '跟随系统外观，自动在浅色与深色间切换',
  light: '始终使用浅色外观',
  dark: '始终使用深色外观',
}

const FALLBACK_SECURITY: SecurityConfig = {
  enabled: false,
  maskSecrets: true,
  maskPersonal: true,
  maskCode: true,
  secretsAction: 'mask',
  personalAction: 'mask',
  codeAction: 'warn',
  customWords: [],
  wordsAnyCase: false,
  wordsWhole: false,
  customRules: [],
  allowlist: [],
  skippedProviders: [],
  codeMaxFiles: 50,
  codeMaxBytes: 2 * 1024 * 1024,
}

const SECRET_ACTION_OPTIONS: Array<{ value: SecurityAction; label: string }> = [
  { value: 'mask', label: '脱敏' },
  { value: 'warn', label: '提醒' },
  { value: 'block', label: '拦截' },
]

const CODE_ACTION_OPTIONS: Array<{ value: SecurityAction; label: string }> = [
  { value: 'warn', label: '提醒' },
  { value: 'block', label: '拦截' },
]

function splitSecurityLines(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
}

function parseSecurityRules(raw: string): SecurityRule[] {
  return splitSecurityLines(raw).map((line) => {
    const eq = line.indexOf('=')
    const kind = eq > 0 ? line.slice(0, eq).trim() : 'CUSTOM_RULE'
    const spec = (eq > 0 ? line.slice(eq + 1) : line).trim()
    if (spec.startsWith('/') && spec.endsWith('/') && spec.length > 2) {
      return { kind, prefix: '', regex: spec.slice(1, -1) }
    }
    return { kind, prefix: spec, regex: '' }
  })
}

function formatSecurityRules(rules: SecurityRule[]): string {
  return rules
    .map((rule) => `${rule.kind || 'CUSTOM_RULE'}=${rule.regex ? `/${rule.regex}/` : rule.prefix}`)
    .join('\n')
}

function parseSkippedProviders(raw: string): string[] {
  return raw
    .split(/[,\n]/)
    .map((item) => item.trim())
    .filter(Boolean)
}

const UI_SCALE_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 90, label: '90%' },
  { value: 100, label: '100%' },
  { value: 110, label: '110%' },
  { value: 125, label: '125%' },
]

const REDUCE_MOTION_OPTIONS: Array<{ value: ReduceMotionMode; label: string }> = [
  { value: 'system', label: '跟随系统' },
  { value: 'on', label: '减少动效' },
  { value: 'off', label: '关闭' },
]

const REDUCE_MOTION_LABELS: Record<ReduceMotionMode, string> = {
  system: '跟随系统',
  on: '减少动效',
  off: '关闭',
}

const PROXY_MODE_OPTIONS: Array<{ value: ProxyMode; label: string }> = [
  { value: 'system', label: '跟随系统' },
  { value: 'manual', label: '手动代理' },
  { value: 'off', label: '不使用' },
]

const TOAST_DURATION_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 2800, label: '短' },
  { value: 4800, label: '标准' },
  { value: 7000, label: '长' },
]

const SESSION_SOURCES: Array<{
  id: string
  label: string
  description: string
  icon: ReactNode
}> = [
  {
    id: 'codex',
    label: 'Codex',
    description: '读取 ~/.codex/sessions 与 archived_sessions 中的会话文件',
    icon: <CodexLogo size={14} />,
  },
  {
    id: 'claude-code',
    label: 'Claude Code',
    description: '读取 ~/.claude/projects 下的项目会话文件',
    icon: <ClaudeLogo size={14} />,
  },
  {
    id: 'qoder',
    label: 'Qoder',
    description: '读取 ~/.qoder/projects 下的项目会话文件',
    icon: <QoderLogo size={14} />,
  },
  {
    id: 'qoder-cn',
    label: 'Qoder CN',
    description: '读取 ~/.qoder-cn/projects 下的项目会话文件',
    icon: <QoderLogo size={14} />,
  },
]

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function validateProxyUrl(raw: string): string | null {
  const value = raw.trim()
  if (!value) return '代理地址不能为空'
  if (value.length > 2048 || /[\u0000-\u001f\u007f]/.test(value)) {
    return '代理地址格式无效'
  }
  try {
    const url = new URL(value)
    const schemeAllowed = ['http:', 'https:', 'socks5:', 'socks5h:'].includes(url.protocol)
    if (!schemeAllowed || !url.hostname) {
      return '仅支持 http、https、socks5、socks5h 地址'
    }
    return null
  } catch {
    return '仅支持 http、https、socks5、socks5h 地址'
  }
}

interface SegmentedOption<T extends string | number> {
  value: T
  label: string
}

function Segmented<T extends string | number>({
  value,
  options,
  onChange,
  label,
  disabled = false,
}: {
  value: T
  options: Array<SegmentedOption<T>>
  onChange: (value: T) => void
  label: string
  disabled?: boolean
}) {
  return (
    <div className={styles.segmented} role="group" aria-label={label}>
      {options.map((option) => {
        const active = option.value === value
        return (
          <button
            key={String(option.value)}
            type="button"
            className={active ? `${styles.segBtn} ${styles.segActive}` : styles.segBtn}
            aria-pressed={active}
            disabled={disabled}
            onClick={() => {
              if (!active) onChange(option.value)
            }}
          >
            {option.label}
          </button>
        )
      })}
    </div>
  )
}

function Section({
  id,
  title,
  hint,
  children,
}: {
  id: string
  title: string
  hint: string
  children: ReactNode
}) {
  return (
    <section className={styles.section} aria-labelledby={`settings-${id}`}>
      <div className={styles.sectionHead}>
        <h2 id={`settings-${id}`} className={styles.sectionTitle}>
          {title}
        </h2>
        <p className={styles.sectionHint}>{hint}</p>
      </div>
      <div className={styles.card}>{children}</div>
    </section>
  )
}

export function SettingsView({
  themeMode,
  onThemeChange,
  preferences,
  onPreferencesChange,
  version,
  configPath,
  dataDir,
  diagnostics,
  onUsageCleared,
}: SettingsViewProps) {
  const { showToast } = useToast()
  const [savingKey, setSavingKey] = useState<string | null>(null)
  const [confirmingClear, setConfirmingClear] = useState(false)
  const [clearingUsage, setClearingUsage] = useState(false)
  const [proxyModeDraft, setProxyModeDraft] = useState<ProxyMode>(
    preferences?.proxyMode ?? 'system',
  )
  const [proxyUrlDraft, setProxyUrlDraft] = useState(preferences?.proxyUrl ?? '')
  const [exportingBackup, setExportingBackup] = useState(false)
  const [pendingImport, setPendingImport] = useState<{ fileName: string; data: unknown } | null>(
    null,
  )
  const [importingBackup, setImportingBackup] = useState(false)
  const importInputRef = useRef<HTMLInputElement>(null)
  const [security, setSecurity] = useState<SecurityConfig | null>(null)
  const [securityDraft, setSecurityDraft] = useState<SecurityConfig>(FALLBACK_SECURITY)
  const [securityError, setSecurityError] = useState<string | null>(null)
  const [securitySaving, setSecuritySaving] = useState(false)
  const [wordsText, setWordsText] = useState('')
  const [rulesText, setRulesText] = useState('')
  const [allowText, setAllowText] = useState('')
  const [skipText, setSkipText] = useState('')
  const [previewText, setPreviewText] = useState('')
  const [previewResult, setPreviewResult] = useState<SecurityPreviewResult | null>(null)
  const [previewBusy, setPreviewBusy] = useState(false)

  const prefs = preferences ?? FALLBACK_PREFERENCES
  const controlsDisabled = preferences === null || savingKey !== null
  const disabledSources = new Set(prefs.disabledSessionSources)

  useEffect(() => {
    setProxyModeDraft(prefs.proxyMode)
    setProxyUrlDraft(prefs.proxyUrl)
  }, [prefs.proxyMode, prefs.proxyUrl])

  useEffect(() => {
    let cancelled = false
    fetchSecurityConfig()
      .then((config) => {
        if (cancelled) return
        setSecurity(config)
        setSecurityDraft(config)
        setWordsText(config.customWords.join('\n'))
        setRulesText(formatSecurityRules(config.customRules))
        setAllowText(config.allowlist.join('\n'))
        setSkipText(config.skippedProviders.join(', '))
        setSecurityError(null)
      })
      .catch((err) => {
        if (!cancelled) setSecurityError(errorMessage(err))
      })
    return () => {
      cancelled = true
    }
  }, [])

  const securityControlsDisabled =
    security === null || securitySaving || securityError !== null

  const draftSecurityConfig = (): SecurityConfig => ({
    ...securityDraft,
    customWords: splitSecurityLines(wordsText),
    customRules: parseSecurityRules(rulesText),
    allowlist: splitSecurityLines(allowText),
    skippedProviders: parseSkippedProviders(skipText),
    codeMaxFiles: Math.max(1, Math.round(Number(securityDraft.codeMaxFiles) || 1)),
    codeMaxBytes: Math.max(
      64 * 1024,
      Math.round(Number(securityDraft.codeMaxBytes) || 2 * 1024 * 1024),
    ),
  })

  const patchSecurityDraft = (patch: Partial<SecurityConfig>) => {
    setSecurityDraft((prev) => ({ ...prev, ...patch }))
    setPreviewResult(null)
  }

  const handleSaveSecurity = async () => {
    if (securityControlsDisabled) return
    setSecuritySaving(true)
    try {
      const saved = await updateSecurityConfig(draftSecurityConfig())
      setSecurity(saved)
      setSecurityDraft(saved)
      setWordsText(saved.customWords.join('\n'))
      setRulesText(formatSecurityRules(saved.customRules))
      setAllowText(saved.allowlist.join('\n'))
      setSkipText(saved.skippedProviders.join(', '))
      setPreviewResult(null)
      showToast(
        'success',
        saved.enabled
          ? '安全防护已保存，下个请求生效'
          : '安全防护已关闭，下个请求生效',
      )
    } catch (err) {
      showToast('error', `安全防护保存失败：${errorMessage(err)}`)
    } finally {
      setSecuritySaving(false)
    }
  }

  const handleSecurityPreview = async () => {
    if (!previewText.trim()) {
      showToast('error', '安全防护预览失败：请输入测试文本')
      return
    }
    setPreviewBusy(true)
    try {
      const result = await previewSecurity(previewText, draftSecurityConfig())
      setPreviewResult(result)
    } catch (err) {
      showToast('error', `安全防护预览失败：${errorMessage(err)}`)
    } finally {
      setPreviewBusy(false)
    }
  }

  const updatePrefs = async (
    key: string,
    patch: UpdatePreferencesInput,
    successMessage: string,
    errorPrefix: string,
  ) => {
    if (!preferences || savingKey !== null) return
    setSavingKey(key)
    try {
      const next = await updatePreferences(patch)
      onPreferencesChange(next)
      showToast('success', successMessage)
    } catch (err) {
      showToast('error', `${errorPrefix}失败：${errorMessage(err)}`)
    } finally {
      setSavingKey(null)
    }
  }

  const changeCloseBehavior = (value: 'tray' | 'quit') => {
    void updatePrefs(
      'closeBehavior',
      { closeBehavior: value },
      value === 'tray'
        ? '关闭窗口已设为最小化到托盘，下次关闭生效'
        : '关闭窗口已设为退出，下次关闭生效',
      '关闭窗口设置',
    )
  }

  const changeStartupBehavior = (value: 'window' | 'tray') => {
    void updatePrefs(
      'startupBehavior',
      { startMinimized: value === 'tray' },
      value === 'tray'
        ? '启动时最小化到托盘，下次启动生效'
        : '启动时显示主窗口，下次启动生效',
      '启动设置',
    )
  }

  const changeToastDuration = (value: number) => {
    const option = TOAST_DURATION_OPTIONS.find((item) => item.value === value)
    void updatePrefs(
      'toastDuration',
      { toastDurationMs: value },
      `提示停留时长：${option?.label ?? '自定义'}（${Math.round(value / 100) / 10} 秒）`,
      '提示时长设置',
    )
  }

  const toggleStickyErrors = () => {
    const next = !prefs.stickyErrorToasts
    void updatePrefs(
      'stickyErrors',
      { stickyErrorToasts: next },
      next ? '错误提示已常驻，需手动关闭' : '错误提示已自动收起',
      '错误提示设置',
    )
  }

  const toggleSessionSource = (id: string, label: string) => {
    const enabled = !disabledSources.has(id)
    const nextDisabled = enabled
      ? [...prefs.disabledSessionSources, id]
      : prefs.disabledSessionSources.filter((item) => item !== id)
    void updatePrefs(
      `source:${id}`,
      { disabledSessionSources: nextDisabled },
      enabled ? `已停用 ${label} 会话读取` : `已启用 ${label} 会话读取`,
      '会话读取设置',
    )
  }

  const changeUiScale = (value: number) => {
    void updatePrefs(
      'uiScale',
      { uiScale: value },
      `界面缩放已设为 ${value}%，即时生效`,
      '界面缩放设置',
    )
  }

  const changeReduceMotion = (value: ReduceMotionMode) => {
    void updatePrefs(
      'reduceMotion',
      { reduceMotion: value },
      `动效已设为${REDUCE_MOTION_LABELS[value]}，即时生效`,
      '减少动效设置',
    )
  }

  const changeProxyMode = (value: ProxyMode) => {
    setProxyModeDraft(value)
    if (value === 'manual') {
      const proxyUrl = proxyUrlDraft.trim()
      if (proxyUrl && !validateProxyUrl(proxyUrl) && prefs.proxyMode !== 'manual') {
        void updatePrefs(
          'proxyMode',
          { proxyMode: 'manual' },
          '手动代理已保存，重启后生效',
          '出站代理保存',
        )
      }
      return
    }
    void updatePrefs(
      'proxyMode',
      { proxyMode: value },
      value === 'system'
        ? '出站网络已设为跟随系统，重启后生效'
        : '出站网络已设为不使用，重启后生效',
      '出站网络设置',
    )
  }

  const handleProxyBlur = () => {
    if (!preferences || savingKey !== null) return
    const proxyUrl = proxyUrlDraft.trim()
    const validationError = validateProxyUrl(proxyUrl)
    if (validationError) {
      showToast('error', `出站代理保存失败：${validationError}`)
      return
    }
    if (prefs.proxyMode === 'manual' && proxyUrl === prefs.proxyUrl) return
    void updatePrefs(
      'manualProxy',
      { proxyMode: 'manual', proxyUrl },
      '手动代理已保存，重启后生效',
      '出站代理保存',
    )
  }

  const handleClearUsage = async () => {
    if (clearingUsage) return
    setClearingUsage(true)
    try {
      await clearUsage()
      setConfirmingClear(false)
      onUsageCleared()
      showToast('success', '用量记录已清空')
    } catch (err) {
      showToast('error', `清空用量失败：${errorMessage(err)}`)
    } finally {
      setClearingUsage(false)
    }
  }

  const handleOpenDirectory = async (kind: 'config' | 'data') => {
    const label = kind === 'config' ? '配置目录' : '数据目录'
    try {
      await openDirectory(kind)
    } catch (err) {
      showToast('error', `打开${label}失败：${errorMessage(err)}`)
    }
  }

  const handleExportBackup = async () => {
    if (exportingBackup || importingBackup) return
    setExportingBackup(true)
    try {
      await exportConfigBackup()
      showToast('success', '配置备份已导出至数据目录 backups')
    } catch (err) {
      showToast('error', `导出备份失败：${errorMessage(err)}`)
    } finally {
      setExportingBackup(false)
    }
  }

  const handleImportFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    if (file.size > 20 * 1024 * 1024) {
      showToast('error', '导入备份失败：文件不能超过 20 MB')
      return
    }
    try {
      const text = await file.text()
      let parsed: unknown
      try {
        parsed = JSON.parse(text)
      } catch {
        showToast('error', '导入备份失败：文件不是有效的 JSON')
        return
      }
      setPendingImport({ fileName: file.name, data: parsed })
    } catch (err) {
      showToast('error', `读取备份失败：${errorMessage(err)}`)
    }
  }

  const handleConfirmImport = async () => {
    if (!pendingImport || importingBackup) return
    setImportingBackup(true)
    try {
      await importConfigBackup(pendingImport.data)
      setPendingImport(null)
      showToast('success', '配置已恢复，重启后生效')
    } catch (err) {
      showToast('error', `导入备份失败：${errorMessage(err)}`)
    } finally {
      setImportingBackup(false)
    }
  }

  return (
    <div className={`anim ${styles.page}`}>
      <Section id="appearance" title="外观" hint="界面主题、缩放与动效">
        <div className={styles.row}>
          <div className={styles.label}>
            主题
            <small>{THEME_DESCRIPTIONS[themeMode]}</small>
          </div>
          <div className={styles.control}>
            <ThemeSwitch value={themeMode} onChange={onThemeChange} />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            界面缩放
            <small>整体缩放文字、图标与间距，保存后立即生效</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={prefs.uiScale}
              options={UI_SCALE_OPTIONS}
              onChange={changeUiScale}
              label="界面缩放"
              disabled={controlsDisabled}
            />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            减少动效
            <small>开启后禁用界面过渡与动画；跟随系统时采用系统偏好</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={prefs.reduceMotion}
              options={REDUCE_MOTION_OPTIONS}
              onChange={changeReduceMotion}
              label="减少动效"
              disabled={controlsDisabled}
            />
          </div>
        </div>
      </Section>

      <Section id="desktop" title="启动与托盘" hint="启动行为和关闭窗口方式">
        <div className={styles.row}>
          <div className={styles.label}>
            关闭窗口时
            <small>关闭主窗口后的行为，下次关闭窗口时生效</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={prefs.closeBehavior}
              options={[
                { value: 'tray', label: '最小化到托盘' },
                { value: 'quit', label: '退出 AntX' },
              ]}
              onChange={changeCloseBehavior}
              label="关闭窗口行为"
              disabled={controlsDisabled}
            />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            启动时
            <small>启动 AntX 时的窗口状态，下次启动生效</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={prefs.startMinimized ? 'tray' : 'window'}
              options={[
                { value: 'window', label: '显示主窗口' },
                { value: 'tray', label: '最小化到托盘' },
              ]}
              onChange={changeStartupBehavior}
              label="启动窗口状态"
              disabled={controlsDisabled}
            />
          </div>
        </div>
      </Section>

      <Section id="data" title="数据与隐私" hint="本机数据读取范围和存储清理">
        {SESSION_SOURCES.map((source) => {
          const enabled = !disabledSources.has(source.id)
          return (
            <div key={source.id} className={styles.row}>
              <div className={styles.label}>
                <span className={styles.labelTitle}>
                  <span className={styles.sourceIcon} aria-hidden="true">
                    {source.icon}
                  </span>
                  {source.label}
                </span>
                <small>{source.description}</small>
              </div>
              <div className={styles.control}>
                <Toggle
                  checked={enabled}
                  onChange={() => toggleSessionSource(source.id, source.label)}
                  label={`读取 ${source.label} 会话`}
                  disabled={controlsDisabled}
                />
              </div>
            </div>
          )
        })}
        <div className={styles.row}>
          <div className={styles.label}>
            用量记录
            <small>清空全部历史请求与 Token 统计；供应商、会话和配置不受影响</small>
          </div>
          <div className={styles.control}>
            {confirmingClear ? (
              <>
                <span className={styles.confirmText}>确认清空？</span>
                <button
                  type="button"
                  className={`${styles.actionBtn} ${styles.dangerSolid}`}
                  disabled={clearingUsage}
                  onClick={() => void handleClearUsage()}
                >
                  {clearingUsage ? '清空中…' : '确认清空'}
                </button>
                <button
                  type="button"
                  className={styles.actionBtn}
                  disabled={clearingUsage}
                  onClick={() => setConfirmingClear(false)}
                >
                  取消
                </button>
              </>
            ) : (
              <button
                type="button"
                className={`${styles.actionBtn} ${styles.dangerBtn}`}
                disabled={controlsDisabled || clearingUsage}
                onClick={() => setConfirmingClear(true)}
              >
                <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                清空记录
              </button>
            )}
          </div>
        </div>
      </Section>

      <Section id="security" title="安全防护" hint="发往模型的请求在离开本机前检测脱敏，响应自动还原">
        {securityError ? (
          <div className={styles.row}>
            <div className={styles.label}>
              <span>读取安全防护配置失败：{securityError}</span>
              <small>请确认本地网关服务正在运行</small>
            </div>
            <div className={styles.control}>
              <button
                type="button"
                className={styles.actionBtn}
                onClick={() => {
                  setSecurityError(null)
                  fetchSecurityConfig()
                    .then((config) => {
                      setSecurity(config)
                      setSecurityDraft(config)
                      setWordsText(config.customWords.join('\n'))
                      setRulesText(formatSecurityRules(config.customRules))
                      setAllowText(config.allowlist.join('\n'))
                      setSkipText(config.skippedProviders.join(', '))
                    })
                    .catch((err) => setSecurityError(errorMessage(err)))
                }}
              >
                重试
              </button>
            </div>
          </div>
        ) : null}
        <div className={styles.row}>
          <div className={styles.label}>
            <span className={styles.labelTitle}>
              <ShieldCheck size={14} strokeWidth={1.9} aria-hidden="true" />
              安全防护
            </span>
            <small>
              开启后，经过 AntX 的请求在发出前检测密钥、个人信息和批量代码外发；只覆盖经过本地网关的模型请求，不覆盖客户端绕过网关或自行扫盘的行为
            </small>
          </div>
          <div className={styles.control}>
            <Toggle
              checked={securityDraft.enabled}
              onChange={() => patchSecurityDraft({ enabled: !securityDraft.enabled })}
              label="安全防护"
              disabled={security === null || securityError !== null}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            密钥脱敏
            <small>API Key、私钥、JWT、URL 密码、password/secret/token 等字段值</small>
          </div>
          <div className={styles.control}>
            <Toggle
              checked={securityDraft.maskSecrets}
              onChange={() => patchSecurityDraft({ maskSecrets: !securityDraft.maskSecrets })}
              label="密钥脱敏"
              disabled={security === null || securityError !== null}
            />
            <Segmented
              value={securityDraft.secretsAction}
              options={SECRET_ACTION_OPTIONS}
              onChange={(value) => patchSecurityDraft({ secretsAction: value })}
              label="密钥命中动作"
              disabled={security === null || securityError !== null || !securityDraft.maskSecrets}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            个人信息脱敏
            <small>邮箱、中国大陆手机号、身份证号、银行卡号（带校验位检查）</small>
          </div>
          <div className={styles.control}>
            <Toggle
              checked={securityDraft.maskPersonal}
              onChange={() => patchSecurityDraft({ maskPersonal: !securityDraft.maskPersonal })}
              label="个人信息脱敏"
              disabled={security === null || securityError !== null}
            />
            <Segmented
              value={securityDraft.personalAction}
              options={SECRET_ACTION_OPTIONS}
              onChange={(value) => patchSecurityDraft({ personalAction: value })}
              label="个人信息命中动作"
              disabled={security === null || securityError !== null || !securityDraft.maskPersonal}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            代码批量外发检测
            <small>检测请求体积、Git diff 文件数量和 .git 结构，疑似整仓上传时提醒或拦截</small>
          </div>
          <div className={styles.control}>
            <Toggle
              checked={securityDraft.maskCode}
              onChange={() => patchSecurityDraft({ maskCode: !securityDraft.maskCode })}
              label="代码批量外发检测"
              disabled={security === null || securityError !== null}
            />
            <Segmented
              value={securityDraft.codeAction === 'block' ? 'block' : 'warn'}
              options={CODE_ACTION_OPTIONS}
              onChange={(value) => patchSecurityDraft({ codeAction: value })}
              label="代码外发命中动作"
              disabled={security === null || securityError !== null || !securityDraft.maskCode}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            代码外发阈值
            <small>文件数或请求体大小任一超过阈值即命中，最小请求体阈值 64 KB</small>
          </div>
          <div className={styles.control}>
            <label className={styles.inlineField}>
              <span>文件数</span>
              <input
                type="number"
                min={1}
                max={100000}
                className={styles.numberInput}
                value={securityDraft.codeMaxFiles}
                disabled={security === null || securityError !== null}
                onChange={(event) =>
                  patchSecurityDraft({ codeMaxFiles: Number(event.target.value) || 0 })
                }
              />
            </label>
            <label className={styles.inlineField}>
              <span>体积</span>
              <input
                type="number"
                min={64}
                max={512 * 1024}
                className={styles.numberInput}
                value={Math.round(securityDraft.codeMaxBytes / 1024)}
                disabled={security === null || securityError !== null}
                onChange={(event) =>
                  patchSecurityDraft({
                    codeMaxBytes: Math.max(64, Number(event.target.value) || 0) * 1024,
                  })
                }
              />
              <span>KB</span>
            </label>
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            自定义脱敏词
            <small>每行一个，匹配名称、项目代号或内部主机名；大小写和整词匹配按下方开关</small>
          </div>
          <div className={styles.control}>
            <textarea
              className={styles.securityTextarea}
              rows={3}
              value={wordsText}
              placeholder={'Nightjar\n内部项目代号'}
              spellCheck={false}
              disabled={security === null || securityError !== null}
              onChange={(event) => {
                setWordsText(event.target.value)
                setPreviewResult(null)
              }}
            />
            <label className={styles.checkField}>
              <input
                type="checkbox"
                checked={securityDraft.wordsAnyCase}
                disabled={security === null || securityError !== null}
                onChange={(event) => patchSecurityDraft({ wordsAnyCase: event.target.checked })}
              />
              不区分大小写
            </label>
            <label className={styles.checkField}>
              <input
                type="checkbox"
                checked={securityDraft.wordsWhole}
                disabled={security === null || securityError !== null}
                onChange={(event) => patchSecurityDraft({ wordsWhole: event.target.checked })}
              />
              仅整词匹配
            </label>
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            自定义脱敏规则
            <small>每行一条，格式「名称=前缀」或「名称=/正则/」，用于公司内部 Key 等</small>
          </div>
          <div className={styles.control}>
            <textarea
              className={styles.securityTextarea}
              rows={3}
              value={rulesText}
              placeholder={'内部 Key=oc_sk_\n内部 Token=/ns-[0-9a-f]{12}/'}
              spellCheck={false}
              disabled={security === null || securityError !== null}
              onChange={(event) => {
                setRulesText(event.target.value)
                setPreviewResult(null)
              }}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            从不脱敏白名单
            <small>每行一个完整值，命中后原样发送；适合测试 Key 或必须让模型读取的值</small>
          </div>
          <div className={styles.control}>
            <textarea
              className={styles.securityTextarea}
              rows={2}
              value={allowText}
              placeholder={'ops@acme.io\nsk-test-example'}
              spellCheck={false}
              disabled={security === null || securityError !== null}
              onChange={(event) => {
                setAllowText(event.target.value)
                setPreviewResult(null)
              }}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            不脱敏的供应商
            <small>供应商 ID 逗号分隔，适合本地或局域网模型；非本地供应商开启后请求将不会被脱敏</small>
          </div>
          <div className={styles.control}>
            <input
              type="text"
              className={styles.proxyInput}
              value={skipText}
              placeholder="ollama, lmstudio"
              spellCheck={false}
              disabled={security === null || securityError !== null}
              onChange={(event) => {
                setSkipText(event.target.value)
                setPreviewResult(null)
              }}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.label}>
            保存安全防护
            <small>保存后下个请求立即生效，无需重启；原值只在内存中，日志和用量记录只保留命中类型与次数</small>
          </div>
          <div className={styles.control}>
            <button
              type="button"
              className={styles.actionBtn}
              disabled={securityControlsDisabled}
              onClick={() => void handleSaveSecurity()}
            >
              {securitySaving ? '保存中…' : '保存安全防护'}
            </button>
          </div>
        </div>

        <div className={styles.securityPreviewRow}>
          <div className={styles.label}>
            试一试
            <small>输入一段文本，查看发往供应商前会变成什么；预览内容不会保存</small>
          </div>
          <textarea
            className={styles.securityTextareaWide}
            rows={3}
            value={previewText}
            placeholder="例如：OPENAI_API_KEY=sk-proj-...，邮箱 user@acme.com，手机号 13800138000"
            spellCheck={false}
            onChange={(event) => {
              setPreviewText(event.target.value)
              setPreviewResult(null)
            }}
          />
          <div className={styles.securityPreviewActions}>
            <button
              type="button"
              className={styles.actionBtn}
              disabled={previewBusy || !previewText.trim()}
              onClick={() => void handleSecurityPreview()}
            >
              {previewBusy ? '检测中…' : '预览结果'}
            </button>
            {previewResult ? (
              <span className={styles.previewSummary}>
                命中 {previewResult.hits.length} 类：脱敏 {previewResult.masked} · 提醒{' '}
                {previewResult.warned} · 拦截 {previewResult.blocked}
              </span>
            ) : null}
          </div>
          {previewResult ? (
            <>
              {previewResult.hits.length > 0 ? (
                <div className={styles.previewHits}>
                  {previewResult.hits.map((hit) => (
                    <span key={`${hit.kind}:${hit.action}`} className={styles.previewHit}>
                      {hit.kind} × {hit.count}（{hit.action}
                      ）
                    </span>
                  ))}
                </div>
              ) : null}
              <pre className={styles.securityPreviewOutput}>{previewResult.output}</pre>
            </>
          ) : null}
        </div>
      </Section>

      <Section id="network" title="网络" hint="访问上游供应商时的出站代理">
        <div className={styles.row}>
          <div className={styles.label}>
            出站网络
            <small>访问上游供应商时使用的网络方式；跟随系统时读取系统代理环境变量，保存后重启 AntX 生效</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={proxyModeDraft}
              options={PROXY_MODE_OPTIONS}
              onChange={changeProxyMode}
              label="出站网络模式"
              disabled={controlsDisabled}
            />
          </div>
        </div>
        {proxyModeDraft === 'manual' && (
          <div className={styles.row}>
            <div className={styles.label}>
              代理地址
              <small>支持 http://、https://、socks5:// 或 socks5h://，填写完成后自动保存，重启 AntX 生效</small>
            </div>
            <div className={styles.control}>
              <input
                type="url"
                className={styles.proxyInput}
                value={proxyUrlDraft}
                placeholder="http://127.0.0.1:7890"
                aria-label="代理地址"
                spellCheck={false}
                autoComplete="off"
                disabled={controlsDisabled}
                onChange={(event) => setProxyUrlDraft(event.target.value)}
                onBlur={handleProxyBlur}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    event.preventDefault()
                    event.currentTarget.blur()
                  }
                }}
              />
            </div>
          </div>
        )}
      </Section>

      <Section id="notifications" title="通知与提示" hint="顶部消息提示的显示方式">
        <div className={styles.row}>
          <div className={styles.label}>
            消息提示停留时长
            <small>顶部消息提示自动收起前的等待时间，保存后立即生效</small>
          </div>
          <div className={styles.control}>
            <Segmented
              value={prefs.toastDurationMs}
              options={TOAST_DURATION_OPTIONS}
              onChange={changeToastDuration}
              label="消息提示停留时长"
              disabled={controlsDisabled}
            />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            错误提示常驻
            <small>开启后错误提示保持显示，直到手动关闭；保存后立即生效</small>
          </div>
          <div className={styles.control}>
            <Toggle
              checked={prefs.stickyErrorToasts}
              onChange={toggleStickyErrors}
              label="错误提示常驻"
              disabled={controlsDisabled}
            />
          </div>
        </div>
      </Section>

      <Section id="about" title="关于与维护" hint="版本信息、本地目录和诊断">
        <div className={styles.row}>
          <div className={styles.label}>
            AntX
            <small>本地 AI 网关桌面版</small>
          </div>
          <div className={styles.control}>
            <span className={styles.versionBadge}>{version ? `v${version}` : '—'}</span>
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            配置备份
            <small>导出当前配置、API Key 与加密凭据到数据目录 backups；导入将覆盖现有配置，重启 AntX 后生效</small>
          </div>
          <div className={styles.control}>
            {pendingImport ? (
              <>
                <span className={`${styles.confirmText} ${styles.backupConfirmText}`}>
                  将覆盖当前配置，需重启生效
                </span>
                <button
                  type="button"
                  className={`${styles.actionBtn} ${styles.dangerSolid}`}
                  disabled={importingBackup}
                  onClick={() => void handleConfirmImport()}
                >
                  {importingBackup ? '导入中…' : '确认导入'}
                </button>
                <button
                  type="button"
                  className={styles.actionBtn}
                  disabled={importingBackup}
                  onClick={() => setPendingImport(null)}
                >
                  取消
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className={styles.actionBtn}
                  disabled={exportingBackup || importingBackup}
                  onClick={() => void handleExportBackup()}
                >
                  <Download size={13} strokeWidth={1.8} aria-hidden="true" />
                  {exportingBackup ? '导出中…' : '导出备份'}
                </button>
                <button
                  type="button"
                  className={styles.actionBtn}
                  disabled={exportingBackup || importingBackup}
                  onClick={() => importInputRef.current?.click()}
                >
                  <Upload size={13} strokeWidth={1.8} aria-hidden="true" />
                  导入备份
                </button>
                <input
                  ref={importInputRef}
                  type="file"
                  accept=".json,application/json"
                  className={styles.fileInput}
                  tabIndex={-1}
                  aria-hidden="true"
                  onChange={(event) => void handleImportFileChange(event)}
                />
              </>
            )}
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            配置目录
            <small className={styles.pathText}>{configPath || '—'}</small>
          </div>
          <div className={styles.control}>
            <button
              type="button"
              className={styles.actionBtn}
              onClick={() => void handleOpenDirectory('config')}
            >
              <FolderOpen size={13} strokeWidth={1.8} aria-hidden="true" />
              打开目录
            </button>
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            数据目录
            <small className={styles.pathText}>{dataDir || '—'}</small>
          </div>
          <div className={styles.control}>
            <button
              type="button"
              className={styles.actionBtn}
              onClick={() => void handleOpenDirectory('data')}
            >
              <FolderOpen size={13} strokeWidth={1.8} aria-hidden="true" />
              打开目录
            </button>
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            诊断信息
            <small>版本、网关地址、配置目录和供应商数量，便于排查问题</small>
          </div>
          <div className={styles.control}>
            <CopyButton value={diagnostics} label="复制诊断" />
          </div>
        </div>
      </Section>
    </div>
  )
}
