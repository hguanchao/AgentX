import { useEffect, useRef, useState, type ChangeEvent, type ReactNode } from 'react'
import { Download, FolderOpen, Monitor, Moon, Sun, Trash2, Upload } from 'lucide-react'
import {
  clearUsage,
  exportConfigBackup,
  importConfigBackup,
  openDirectory,
  updatePreferences,
  type PreferencesPayload,
  type ProxyMode,
  type ReduceMotionMode,
  type UpdatePreferencesInput,
} from '@/api/client'
import { ClaudeLogo, CodexLogo, QoderLogo } from '@/components/BrandLogos'
import { CopyButton } from '@/components/CopyButton'
import { Section, Segmented } from '@/components/SettingsControls'
import { Button, Input, Switch, Tabs, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import type { ThemeMode } from '@/types'
import { SettingsCapabilitiesSection } from './SettingsCapabilitiesSection'
import { SettingsSecuritySection } from './SettingsSecuritySection'
import styles from './SettingsView.module.css'

interface SettingsViewProps {
  themeMode: ThemeMode
  onThemeChange: (mode: ThemeMode) => void
  preferences: PreferencesPayload | null
  onPreferencesChange: (next: PreferencesPayload) => void
  version: string
  configPath: string
  dataDir: string
  gatewayUrl: string
  diagnostics: string
  onUsageCleared: () => void
  /** 从安全防护页跳转过来时定位到指定分区。 */
  initialSection?: string | null
  onOpenSecurityObservations?: () => void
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

const UI_SCALE_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 90, label: '90%' },
  { value: 100, label: '100%' },
  { value: 110, label: '110%' },
  { value: 125, label: '125%' },
]

const REDUCE_MOTION_OPTIONS: Array<{ value: ReduceMotionMode; label: string }> = [
  { value: 'system', label: '跟随系统' },
  { value: 'on', label: '始终减少' },
  { value: 'off', label: '不减少' },
]

const REDUCE_MOTION_LABELS: Record<ReduceMotionMode, string> = {
  system: '跟随系统',
  on: '始终减少',
  off: '不减少',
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

const SETTINGS_SECTIONS: Array<{ id: string; label: string }> = [
  { id: 'appearance', label: '外观' },
  { id: 'desktop', label: '启动与托盘' },
  { id: 'data', label: '数据与隐私' },
  { id: 'security', label: '安全防护' },
  { id: 'capabilities', label: '模型能力' },
  { id: 'network', label: '网络' },
  { id: 'notifications', label: '通知与提示' },
  { id: 'about', label: '关于与维护' },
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

export function SettingsView({
  themeMode,
  onThemeChange,
  preferences,
  onPreferencesChange,
  version,
  configPath,
  dataDir,
  gatewayUrl,
  diagnostics,
  onUsageCleared,
  initialSection,
  onOpenSecurityObservations,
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
  const [activeSection, setActiveSection] = useState(initialSection ?? 'appearance')
  const importInputRef = useRef<HTMLInputElement>(null)
  const pageRef = useRef<HTMLDivElement>(null)
  const navRef = useRef<HTMLDivElement>(null)
  const clickLockRef = useRef<string | null>(null)
  const prefs = preferences ?? FALLBACK_PREFERENCES
  const controlsDisabled = preferences === null || savingKey !== null
  const disabledSources = new Set(prefs.disabledSessionSources)

  useEffect(() => {
    const scroller = pageRef.current?.closest('main')
    if (!scroller) return
    let frame = 0
    const updateActive = () => {
      frame = 0
      if (clickLockRef.current) return
      const scrollerRect = scroller.getBoundingClientRect()
      const navRect = navRef.current?.getBoundingClientRect()
      let threshold = scrollerRect.top + 70
      if (navRect && navRect.height > 0) {
        threshold = Math.max(threshold, navRect.bottom + 12)
      }
      let current = SETTINGS_SECTIONS[0]?.id ?? 'appearance'
      if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2) {
        current = SETTINGS_SECTIONS[SETTINGS_SECTIONS.length - 1]?.id ?? current
      } else {
        for (const section of SETTINGS_SECTIONS) {
          const element = document.getElementById(`settings-${section.id}`)
          if (element && element.getBoundingClientRect().top <= threshold) {
            current = section.id
          }
        }
      }
      setActiveSection((previous) => (previous === current ? previous : current))
    }
    const onScroll = () => {
      if (clickLockRef.current) return
      if (!frame) frame = requestAnimationFrame(updateActive)
    }
    const releaseClickLock = (event?: Event) => {
      if (!clickLockRef.current) return
      if (
        event?.type === 'pointerdown' &&
        event.target instanceof Element &&
        event.target !== scroller
      ) {
        return
      }
      clickLockRef.current = null
    }
    updateActive()
    scroller.addEventListener('scroll', onScroll, { passive: true })
    scroller.addEventListener('wheel', releaseClickLock, { passive: true })
    scroller.addEventListener('touchstart', releaseClickLock, { passive: true })
    scroller.addEventListener('pointerdown', releaseClickLock, { passive: true })
    scroller.addEventListener('keydown', releaseClickLock)
    window.addEventListener('resize', onScroll)
    const observer =
      typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(onScroll)
    if (observer && pageRef.current) observer.observe(pageRef.current)
    return () => {
      if (frame) cancelAnimationFrame(frame)
      scroller.removeEventListener('scroll', onScroll)
      scroller.removeEventListener('wheel', releaseClickLock)
      scroller.removeEventListener('touchstart', releaseClickLock)
      scroller.removeEventListener('pointerdown', releaseClickLock)
      scroller.removeEventListener('keydown', releaseClickLock)
      window.removeEventListener('resize', onScroll)
      observer?.disconnect()
    }
  }, [])

  const jumpToSection = (id: string) => {
    clickLockRef.current = id
    setActiveSection(id)
    const scroller = pageRef.current?.closest('main')
    const target = document.getElementById(`settings-${id}`)
    if (!target || !scroller) return
    const navHeight = navRef.current?.getBoundingClientRect().height ?? 0
    const scrollerTop = scroller.getBoundingClientRect().top
    const targetTop =
      target.getBoundingClientRect().top - scrollerTop + scroller.scrollTop
    const isLast = id === SETTINGS_SECTIONS[SETTINGS_SECTIONS.length - 1]?.id
    const maxScroll = scroller.scrollHeight - scroller.clientHeight
    const top = isLast
      ? maxScroll
      : Math.min(maxScroll, Math.max(0, targetTop - navHeight - 18))
    scroller.scrollTo({ top, behavior: 'smooth' })
  }

  useEffect(() => {
    if (!initialSection) return
    const frame = requestAnimationFrame(() => jumpToSection(initialSection))
    return () => cancelAnimationFrame(frame)
    // 仅在首次进入设置页或跳转目标变化时定位分区。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialSection])

  useEffect(() => {
    setProxyModeDraft(prefs.proxyMode)
    setProxyUrlDraft(prefs.proxyUrl)
  }, [prefs.proxyMode, prefs.proxyUrl])

  const updatePrefs = async (
    key: string,
    patch: UpdatePreferencesInput,
    successMessage: string,
    errorPrefix: string,
  ): Promise<boolean> => {
    if (!preferences || savingKey !== null) return false
    setSavingKey(key)
    try {
      const next = await updatePreferences(patch)
      onPreferencesChange(next)
      showToast('success', successMessage)
      return true
    } catch (err) {
      showToast('error', `${errorPrefix}失败：${errorText(err)}`)
      return false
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
    const previous = prefs.proxyMode
    if (value === previous) return
    setProxyModeDraft(value)
    if (value === 'manual') {
      const proxyUrl = proxyUrlDraft.trim()
      if (proxyUrl && validateProxyUrl(proxyUrl)) {
        void updatePrefs(
          'proxyMode',
          { proxyMode: 'manual', proxyUrl },
          '手动代理已保存，重启后生效',
          '出站代理保存',
        ).then((saved) => {
          if (!saved) setProxyModeDraft(previous)
        })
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
    ).then((saved) => {
      if (!saved) setProxyModeDraft(previous)
    })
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
      showToast('error', `清空用量失败：${errorText(err)}`)
    } finally {
      setClearingUsage(false)
    }
  }

  const handleOpenDirectory = async (kind: 'config' | 'data') => {
    const label = kind === 'config' ? '配置目录' : '数据目录'
    try {
      await openDirectory(kind)
    } catch (err) {
      showToast('error', `打开${label}失败：${errorText(err)}`)
    }
  }

  const handleExportBackup = async () => {
    if (exportingBackup || importingBackup) return
    setExportingBackup(true)
    try {
      await exportConfigBackup()
      showToast('success', '配置备份已导出至数据目录 backups')
    } catch (err) {
      showToast('error', `导出备份失败：${errorText(err)}`)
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
      showToast('error', `读取备份失败：${errorText(err)}`)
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
      showToast('error', `导入备份失败：${errorText(err)}`)
    } finally {
      setImportingBackup(false)
    }
  }

  return (
    <div ref={pageRef} className={`anim ${styles.page}`}>
      <div ref={navRef} className={styles.sectionNav}>
        <Tabs
          variant="tabs"
          value={activeSection}
          options={SETTINGS_SECTIONS.map((section) => ({
            value: section.id,
            label: section.label,
          }))}
          onChange={jumpToSection}
          label="设置分组"
        />
      </div>

      <Section id="appearance" title="外观" hint="界面主题、缩放与动效" badge="即时生效">
        <div className={styles.row}>
          <div className={styles.label}>
            主题
            <small>{THEME_DESCRIPTIONS[themeMode]}</small>
          </div>
          <div className={styles.control}>
            <Tabs
              label="主题"
              value={themeMode}
              onChange={onThemeChange}
              options={[
                {
                  value: 'system',
                  label: (
                    <>
                      <Monitor size={14} strokeWidth={1.8} aria-hidden="true" />
                      <span>系统</span>
                    </>
                  ),
                },
                {
                  value: 'light',
                  label: (
                    <>
                      <Sun size={14} strokeWidth={1.8} aria-hidden="true" />
                      <span>浅色</span>
                    </>
                  ),
                },
                {
                  value: 'dark',
                  label: (
                    <>
                      <Moon size={14} strokeWidth={1.8} aria-hidden="true" />
                      <span>深色</span>
                    </>
                  ),
                },
              ]}
            />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            界面缩放
            <small>整体缩放文字、图标与间距，选择后立即生效</small>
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

      <Section id="desktop" title="启动与托盘" hint="启动行为和关闭窗口方式" badge="即时生效">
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
                { value: 'quit', label: '退出 AgentX' },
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
            <small>启动 AgentX 时的窗口状态，下次启动生效</small>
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

      <Section id="data" title="数据与隐私" hint="本机数据读取范围和存储清理" badge="即时生效">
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
                <Switch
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
                <Button
                  type="button"
                  size="sm" variant="danger"
                  disabled={clearingUsage}
                  onClick={() => void handleClearUsage()}
                >
                  {clearingUsage ? '清空中…' : '确认清空'}
                </Button>
                <Button
                  type="button"
                  size="sm" variant="secondary"
                  disabled={clearingUsage}
                  onClick={() => setConfirmingClear(false)}
                >
                  取消
                </Button>
              </>
            ) : (
              <Button
                type="button"
                size="sm" variant="danger-soft"
                disabled={controlsDisabled || clearingUsage}
                onClick={() => setConfirmingClear(true)}
              >
                <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                清空记录
              </Button>
            )}
          </div>
        </div>
      </Section>

      <SettingsSecuritySection onOpenObservations={onOpenSecurityObservations} />
      <SettingsCapabilitiesSection gatewayUrl={gatewayUrl} />
      <Section id="network" title="网络" hint="访问上游供应商时的出站代理" badge="即时生效">
        <div className={styles.row}>
          <div className={styles.label}>
            出站网络
            <small>访问上游供应商时使用的网络方式；跟随系统时读取系统代理设置（Windows 系统代理或环境变量），切换后重启 AgentX 生效</small>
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
              <small>支持 http://、https://、socks5:// 或 socks5h://，填写完成后自动保存，重启 AgentX 生效</small>
            </div>
            <div className={styles.control}>
              <Input
                type="url"
                size="sm"
                mono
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

      <Section id="notifications" title="通知与提示" hint="顶部消息提示的显示方式" badge="即时生效">
        <div className={styles.row}>
          <div className={styles.label}>
            消息提示停留时长
            <small>顶部消息提示自动收起前的等待时间，选择后立即生效</small>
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
            <small>开启后错误提示保持显示，直到手动关闭；选择后立即生效</small>
          </div>
          <div className={styles.control}>
            <Switch
              checked={prefs.stickyErrorToasts}
              onChange={toggleStickyErrors}
              label="错误提示常驻"
              disabled={controlsDisabled}
            />
          </div>
        </div>
      </Section>

      <Section id="about" title="关于与维护" hint="版本信息、本地目录和诊断" badge="手动操作">
        <div className={styles.row}>
          <div className={styles.label}>
            AgentX
            <small>本地 AI 网关桌面版</small>
          </div>
          <div className={styles.control}>
            <span className={styles.versionBadge}>{version ? `v${version}` : '—'}</span>
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            配置备份
            <small>导出当前配置、API Key 与加密凭据到数据目录 backups；导入将覆盖现有配置，重启 AgentX 后生效</small>
          </div>
          <div className={styles.control}>
            {pendingImport ? (
              <>
                <span className={`${styles.confirmText} ${styles.backupConfirmText}`}>
                  将覆盖当前配置，需重启生效
                </span>
                <Button
                  type="button"
                  size="sm" variant="danger"
                  disabled={importingBackup}
                  onClick={() => void handleConfirmImport()}
                >
                  {importingBackup ? '导入中…' : '确认导入'}
                </Button>
                <Button
                  type="button"
                  size="sm" variant="secondary"
                  disabled={importingBackup}
                  onClick={() => setPendingImport(null)}
                >
                  取消
                </Button>
              </>
            ) : (
              <>
                <Button
                  type="button"
                  size="sm" variant="secondary"
                  disabled={exportingBackup || importingBackup}
                  onClick={() => void handleExportBackup()}
                >
                  <Download size={13} strokeWidth={1.8} aria-hidden="true" />
                  {exportingBackup ? '导出中…' : '导出备份'}
                </Button>
                <Button
                  type="button"
                  size="sm" variant="secondary"
                  disabled={exportingBackup || importingBackup}
                  onClick={() => importInputRef.current?.click()}
                >
                  <Upload size={13} strokeWidth={1.8} aria-hidden="true" />
                  导入备份
                </Button>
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
            <Button
              type="button"
              size="sm" variant="secondary"
              onClick={() => void handleOpenDirectory('config')}
            >
              <FolderOpen size={13} strokeWidth={1.8} aria-hidden="true" />
              打开目录
            </Button>
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.label}>
            数据目录
            <small className={styles.pathText}>{dataDir || '—'}</small>
          </div>
          <div className={styles.control}>
            <Button
              type="button"
              size="sm" variant="secondary"
              onClick={() => void handleOpenDirectory('data')}
            >
              <FolderOpen size={13} strokeWidth={1.8} aria-hidden="true" />
              打开目录
            </Button>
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
