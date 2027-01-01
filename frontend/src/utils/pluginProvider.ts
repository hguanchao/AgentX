import type {
  PluginProviderAccount,
  PluginProviderCheckinRecord,
  PluginProviderInfo,
  PluginProviderUsageWindow,
} from '@/api/client'

/** Whether an error message means the provider sign-in has expired. */
export function signInExpiredError(message?: string | null): boolean {
  if (!message) return false
  return /(security token has expired|token (?:has )?expired|refresh token.*(?:invalid|revoked|expired)|invalid_grant|sign-in has (?:expired|lapsed)|sign in again|登录已过期|登录过期|未登录|重新登录)/i.test(
    message,
  )
}

/** Whether any account or the provider-level error indicates an expired login. */
export function providerSignInExpired(
  provider: Pick<PluginProviderInfo, 'accounts' | 'listError'>,
): boolean {
  return (
    provider.accounts.some((account) => Boolean(account.lapsed)) ||
    signInExpiredError(provider.listError)
  )
}

export function formatNumber(value: number): string {
  if (!Number.isFinite(value)) return '0'
  return new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 1 }).format(value)
}

/** Model billing multiplier: keep the vendor's exact precision (0.25x, 0.45x, 0.75x). */
export function formatRate(value: number): string {
  if (!Number.isFinite(value)) return '0'
  return new Intl.NumberFormat('zh-CN', {
    maximumFractionDigits: 4,
    useGrouping: false,
  }).format(value)
}

export function formatContext(tokens: number): string {
  if (!tokens || tokens <= 0) return ''
  if (tokens >= 1_000_000) {
    const millions = tokens / 1_000_000
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1)}M`
  }
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`
  return String(tokens)
}

export function formatReset(value: string): string {
  if (!value) return ''
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
  const deltaMs = date.getTime() - Date.now()
  if (deltaMs <= 0) return '即将重置'
  const minutes = Math.max(1, Math.round(deltaMs / 60_000))
  if (minutes < 60) return `${minutes} 分钟后重置`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} 小时后重置`
  return `${new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date)} 重置`
}

export function formatUntil(value: string): string {
  if (!value) return ''
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
  return new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date)
}

export function localizedWindowName(name: string): string {
  const raw = name.trim()
  if (!raw) return '用量'
  switch (raw.toLowerCase()) {
    case 'credits':
      return '积分'
    case 'extra credits':
      return '额外积分'
    case 'total credits':
      return '总积分'
    default:
      return raw
  }
}

export function localizedUnit(unit: string): string {
  const raw = unit.trim()
  if (!raw) return ''
  if (raw.toLowerCase() === 'credits') return '积分'
  return raw
}

export function usagePercent(window: PluginProviderUsageWindow): number | null {
  if (window.used == null || !Number.isFinite(window.used)) return null
  return Math.max(0, Math.min(100, window.used))
}

export function usageDisplay(window: PluginProviderUsageWindow): string {
  const display = window.display.trim()
  if (display) {
    const text = display.toLowerCase() === 'no plan' ? '无可用套餐' : display
    const unit = localizedUnit(window.unit)
    return unit ? `${text} ${unit}` : text
  }
  if (window.limit > 0) {
    const unit = localizedUnit(window.unit)
    return `${formatNumber(window.amount)} / ${formatNumber(window.limit)}${unit ? ` ${unit}` : ''}`
  }
  return ''
}

export function isCheckinDone(record: PluginProviderCheckinRecord | null | undefined): boolean {
  return record?.outcome === 'claimed' || record?.outcome === 'done'
}

export function checkinSummary(record: PluginProviderCheckinRecord): {
  label: string
  tone: 'ok' | 'warn' | 'error'
} {
  const message = record.message.trim()
  switch (record.outcome) {
    case 'claimed':
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? ` · 连续 ${record.streak} 天` : ''
      return { label: `今日已签到${credit}${streak}`, tone: 'ok' }
    }
    case 'ineligible':
      return { label: message ? `当前不可签到：${message}` : '当前不可签到', tone: 'warn' }
    case 'inactive':
      return {
        label: message
          ? `当前无签到活动：${message === 'no ZCode gift plan to claim' ? '当前没有可领取的 ZCode 赠送计划' : message}`
          : '当前无签到活动',
        tone: 'warn',
      }
    case 'captcha':
      return {
        label: message ? `需要验证码：${message}` : '需要验证码，请在供应商页面签到',
        tone: 'warn',
      }
    case 'action_required':
      return {
        label: message ? `需在供应商页面完成：${message}` : '需在供应商页面完成签到',
        tone: 'warn',
      }
    default:
      return { label: message ? `签到失败：${message}` : '签到失败', tone: 'error' }
  }
}

export function notifyCatalogCheckin(
  showToast: (tone: 'success' | 'info' | 'warn' | 'error', message: string) => void,
  providerName: string,
  record: PluginProviderCheckinRecord | null | undefined,
  single: boolean,
) {
  if (!record) {
    showToast(
      single ? 'info' : 'success',
      single ? `${providerName} 已提交签到` : `${providerName} 签到完成`,
    )
    return
  }
  switch (record.outcome) {
    case 'claimed': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? `，连续 ${record.streak} 天` : ''
      showToast('success', `签到成功${credit}${streak}`)
      return
    }
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      showToast('info', `今日已签到${credit}`)
      return
    }
    case 'ineligible':
      showToast('info', record.message ? `当前不可签到：${record.message}` : '当前不可签到')
      return
    case 'inactive':
      showToast('info', record.message ? `当前无签到活动：${record.message}` : '当前无签到活动')
      return
    case 'captcha':
      showToast(
        'warn',
        record.message ? `签到需要验证码：${record.message}` : '签到需要验证码，请在供应商页面完成签到',
      )
      return
    case 'action_required':
      showToast(
        'warn',
        record.message
          ? `签到需在供应商页面完成：${record.message}`
          : '签到需在供应商页面完成',
      )
      return
    default:
      showToast('error', record.message ? `签到失败：${record.message}` : '签到失败')
  }
}

export function providerAccountTitle(account: PluginProviderAccount): string {
  return account.label || account.accountId || account.key
}

/** 插件登录方式 label 由插件提供、多为英文；常见写法转成中文展示，识别不了的保留原文。 */
export function localizeSignInLabel(label: string): string {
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