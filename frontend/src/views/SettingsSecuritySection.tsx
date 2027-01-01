import { useEffect, useState } from 'react'
import { ShieldCheck } from 'lucide-react'
import {
  fetchPluginProviders,
  fetchProviders,
  fetchSecurityConfig,
  previewSecurity,
  updateSecurityConfig,
  type SecurityAction,
  type SecurityConfig,
  type SecurityPreviewResult,
} from '@/api/client'
import { Section, Segmented } from '@/components/SettingsControls'
import { Button, Input, Switch, Textarea, useToast } from '@/ui'
import { errorText } from '@/utils/errors'
import styles from './SettingsView.module.css'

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

interface SkippableProvider {
  id: string
  name: string
}

/** 「安全防护」设置分区：请求离开本机前的脱敏规则、阈值与预览。 */
export function SettingsSecuritySection() {
  const { showToast } = useToast()
  const [security, setSecurity] = useState<SecurityConfig | null>(null)
  const [securityDraft, setSecurityDraft] = useState<SecurityConfig>(FALLBACK_SECURITY)
  const [securityError, setSecurityError] = useState<string | null>(null)
  const [securitySaving, setSecuritySaving] = useState(false)
  const [providers, setProviders] = useState<SkippableProvider[]>([])
  const [providersLoading, setProvidersLoading] = useState(true)
  const [previewText, setPreviewText] = useState('')
  const [previewResult, setPreviewResult] = useState<SecurityPreviewResult | null>(null)
  const [previewBusy, setPreviewBusy] = useState(false)

  const applySecurity = (config: SecurityConfig) => {
    setSecurity(config)
    setSecurityDraft(config)
  }

  useEffect(() => {
    let cancelled = false
    fetchSecurityConfig()
      .then((config) => {
        if (cancelled) return
        applySecurity(config)
        setSecurityError(null)
      })
      .catch((err) => {
        if (!cancelled) setSecurityError(errorText(err))
      })
    return () => {
      cancelled = true
    }
  }, [])

  useEffect(() => {
    let cancelled = false
    Promise.allSettled([fetchProviders(), fetchPluginProviders()])
      .then(([customProviders, pluginCatalog]) => {
        if (cancelled) return
        const options: SkippableProvider[] = []
        const seen = new Set<string>()
        const add = (id: string, name: string) => {
          const trimmed = id.trim()
          if (!trimmed || seen.has(trimmed)) return
          seen.add(trimmed)
          options.push({ id: trimmed, name: name.trim() || trimmed })
        }
        if (customProviders.status === 'fulfilled') {
          for (const provider of customProviders.value) add(provider.id, provider.name)
        }
        if (pluginCatalog.status === 'fulfilled') {
          for (const provider of pluginCatalog.value.providers) add(provider.id, provider.name)
        }
        setProviders(options)
      })
      .finally(() => {
        if (!cancelled) setProvidersLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [])

  const securityControlsDisabled = security === null || securitySaving || securityError !== null

  const draftSecurityConfig = (): SecurityConfig => ({
    ...securityDraft,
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

  const toggleSkippedProvider = (id: string) => {
    const selected = securityDraft.skippedProviders.includes(id)
    patchSecurityDraft({
      skippedProviders: selected
        ? securityDraft.skippedProviders.filter((item) => item !== id)
        : [...securityDraft.skippedProviders, id],
    })
  }

  const handleSaveSecurity = async () => {
    if (securityControlsDisabled) return
    setSecuritySaving(true)
    try {
      const saved = await updateSecurityConfig(draftSecurityConfig())
      applySecurity(saved)
      setPreviewResult(null)
      showToast(
        'success',
        saved.enabled ? '安全防护已保存，下个请求生效' : '安全防护已关闭，下个请求生效',
      )
    } catch (err) {
      showToast('error', `安全防护保存失败：${errorText(err)}`)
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
      showToast('error', `安全防护预览失败：${errorText(err)}`)
    } finally {
      setPreviewBusy(false)
    }
  }

  const retryLoad = () => {
    setSecurityError(null)
    fetchSecurityConfig()
      .then((config) => applySecurity(config))
      .catch((err) => setSecurityError(errorText(err)))
  }

  const inputsDisabled = security === null || securityError !== null
  const rulesDisabled = inputsDisabled || !securityDraft.enabled
  const ruleRow = (extra?: string) =>
    rulesDisabled ? `${styles.row} ${styles.rowDisabled}${extra ? ` ${extra}` : ''}` : extra ? `${styles.row} ${extra}` : styles.row
  const providerChoices: SkippableProvider[] = [...providers]
  for (const id of securityDraft.skippedProviders) {
    if (!providerChoices.some((provider) => provider.id === id)) {
      providerChoices.push({ id, name: `${id}（当前配置）` })
    }
  }
  providerChoices.sort(
    (left, right) =>
      Number(securityDraft.skippedProviders.includes(right.id)) -
      Number(securityDraft.skippedProviders.includes(left.id)),
  )

  return (
    <Section
      id="security"
      title="安全防护"
      hint="发往模型的请求在离开本机前检测脱敏，响应自动还原"
      badge="需保存"
    >
      {securityError ? (
        <div className={styles.row}>
          <div className={styles.label}>
            <span>读取安全防护配置失败：{securityError}</span>
            <small>请确认本地网关服务正在运行</small>
          </div>
          <div className={styles.control}>
            <Button type="button" size="sm" variant="secondary" onClick={retryLoad}>
              重试
            </Button>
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
            开启后，经过 AgentX 的请求在发出前检测密钥、个人信息和批量代码外发；只覆盖经过本地网关的模型请求，不覆盖客户端绕过网关或自行扫盘的行为
          </small>
        </div>
        <div className={styles.control}>
          <Switch
            checked={securityDraft.enabled}
            onChange={() => patchSecurityDraft({ enabled: !securityDraft.enabled })}
            label="安全防护"
            disabled={inputsDisabled}
          />
        </div>
      </div>

      {!securityDraft.enabled ? (
        <div className={styles.securityOffNotice} role="status">
          安全防护总开关已关闭，以下规则暂不生效；开启总开关后可继续配置。
        </div>
      ) : null}

      <div className={ruleRow()}>
        <div className={styles.label}>
          密钥脱敏
          <small>API Key、私钥、JWT、URL 密码、password/secret/token 等字段值</small>
        </div>
        <div className={styles.control}>
          <Switch
            checked={securityDraft.maskSecrets}
            onChange={() => patchSecurityDraft({ maskSecrets: !securityDraft.maskSecrets })}
            label="密钥脱敏"
            disabled={rulesDisabled}
          />
          <Segmented
            value={securityDraft.secretsAction}
            options={SECRET_ACTION_OPTIONS}
            onChange={(value) => patchSecurityDraft({ secretsAction: value })}
            label="密钥命中动作"
            disabled={rulesDisabled || !securityDraft.maskSecrets}
          />
        </div>
      </div>

      <div className={ruleRow()}>
        <div className={styles.label}>
          个人信息脱敏
          <small>邮箱、中国大陆手机号、身份证号、银行卡号（带校验位检查）</small>
        </div>
        <div className={styles.control}>
          <Switch
            checked={securityDraft.maskPersonal}
            onChange={() => patchSecurityDraft({ maskPersonal: !securityDraft.maskPersonal })}
            label="个人信息脱敏"
            disabled={rulesDisabled}
          />
          <Segmented
            value={securityDraft.personalAction}
            options={SECRET_ACTION_OPTIONS}
            onChange={(value) => patchSecurityDraft({ personalAction: value })}
            label="个人信息命中动作"
            disabled={rulesDisabled || !securityDraft.maskPersonal}
          />
        </div>
      </div>

      <div className={ruleRow()}>
        <div className={styles.label}>
          代码批量外发检测
          <small>检测请求体积、Git diff 文件数量和 .git 结构，疑似整仓上传时提醒或拦截</small>
        </div>
        <div className={styles.control}>
          <Switch
            checked={securityDraft.maskCode}
            onChange={() => patchSecurityDraft({ maskCode: !securityDraft.maskCode })}
            label="代码批量外发检测"
            disabled={rulesDisabled}
          />
          <Segmented
            value={securityDraft.codeAction === 'block' ? 'block' : 'warn'}
            options={CODE_ACTION_OPTIONS}
            onChange={(value) => patchSecurityDraft({ codeAction: value })}
            label="代码外发命中动作"
            disabled={rulesDisabled || !securityDraft.maskCode}
          />
        </div>
      </div>

      <div className={ruleRow()}>
        <div className={styles.label}>
          代码外发阈值
          <small>文件数或请求体大小任一超过阈值即命中，最小请求体阈值 64 KB</small>
        </div>
        <div className={styles.control}>
          <label className={styles.inlineField}>
            <span>文件数</span>
            <Input
              type="number"
              size="sm"
              min={1}
              max={100000}
              mono className={styles.numberInput}
              value={securityDraft.codeMaxFiles}
              disabled={rulesDisabled}
              onChange={(event) =>
                patchSecurityDraft({ codeMaxFiles: Number(event.target.value) || 0 })
              }
            />
          </label>
          <label className={styles.inlineField}>
            <span>体积</span>
            <Input
              type="number"
              size="sm"
              min={64}
              max={512 * 1024}
              mono className={styles.numberInput}
              value={Math.round(securityDraft.codeMaxBytes / 1024)}
              disabled={rulesDisabled}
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

      <div className={ruleRow()}>
        <div className={styles.label}>
          不脱敏的供应商
          <small>从已配置供应商中选择；本地或局域网模型可勾选，非本地供应商勾选后请求将不会被脱敏</small>
        </div>
        <div className={styles.control}>
          {providersLoading && providerChoices.length === 0 ? (
            <span className={styles.providerEmpty}>正在读取供应商列表</span>
          ) : providerChoices.length === 0 ? (
            <span className={styles.providerEmpty}>暂无可选供应商</span>
          ) : (
            <div className={styles.providerChoices}>
              {providerChoices.map((provider) => {
                const checked = securityDraft.skippedProviders.includes(provider.id)
                return (
                  <label
                    key={provider.id}
                    className={`${styles.providerChoice}${checked ? ` ${styles.providerChoiceChecked}` : ''}`}
                    title={provider.id === provider.name ? provider.name : `${provider.name} · ${provider.id}`}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      disabled={rulesDisabled}
                      onChange={() => toggleSkippedProvider(provider.id)}
                    />
                    <span>{provider.name}</span>
                  </label>
                )
              })}
            </div>
          )}
        </div>
      </div>

      <div className={styles.row}>
        <div className={styles.label}>
          保存安全防护
          <small>保存后下个请求立即生效，无需重启；原值只在内存中，日志和用量记录只保留命中类型与次数</small>
        </div>
        <div className={styles.control}>
          <Button
            type="button"
            size="sm" variant="secondary"
            disabled={securityControlsDisabled}
            onClick={() => void handleSaveSecurity()}
          >
            {securitySaving ? '保存中…' : '保存安全防护'}
          </Button>
        </div>
      </div>

      <div className={styles.securityPreviewRow}>
        <div className={styles.label}>
          试一试
          <small>输入一段文本，查看发往供应商前会变成什么；预览内容不会保存</small>
        </div>
        <Textarea
          mono className={styles.securityTextareaWide}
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
          <Button
            type="button"
            size="sm" variant="secondary"
            disabled={previewBusy || !previewText.trim()}
            onClick={() => void handleSecurityPreview()}
          >
            {previewBusy ? '检测中…' : '预览结果'}
          </Button>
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
  )
}
