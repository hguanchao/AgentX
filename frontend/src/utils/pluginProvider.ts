import type {
  PluginProviderAccount,
  PluginProviderActionResult,
  PluginProviderCheckinRecord,
  PluginProviderInfo,
  PluginProviderUsage,
  PluginProviderUsageAction,
  PluginProviderUsageWindow,
} from '@/api/client'

/** 用量查询的默认缓存时间：新鲜期内重新打开账号弹窗不会再次请求。 */
export const PLUGIN_USAGE_CACHE_TTL_MS = 5 * 60_000
/** 读取失败、未读到用量或登录失效时缩短缓存时间，便于尽快重试。 */
const PLUGIN_USAGE_SHORT_TTL_MS = 30_000

export interface PluginProviderUsageCacheEntry {
  data: PluginProviderUsage
  fetchedAt: number
}

const pluginUsageCache = new Map<string, PluginProviderUsageCacheEntry>()

function pluginUsageCacheKey(providerId: string, accountKey: string): string {
  return `${providerId}\0${accountKey}`
}

export function pluginUsageCacheTtl(data: PluginProviderUsage): number {
  return data.error || data.notRead || data.signIn === 'expired'
    ? PLUGIN_USAGE_SHORT_TTL_MS
    : PLUGIN_USAGE_CACHE_TTL_MS
}

export function getPluginProviderUsageCache(
  providerId: string,
  accountKey: string,
): PluginProviderUsageCacheEntry | null {
  return pluginUsageCache.get(pluginUsageCacheKey(providerId, accountKey)) ?? null
}

export function isPluginProviderUsageFresh(
  entry: PluginProviderUsageCacheEntry,
  now = Date.now(),
): boolean {
  return now - entry.fetchedAt < pluginUsageCacheTtl(entry.data)
}

export function setPluginProviderUsageCache(
  providerId: string,
  accountKey: string,
  data: PluginProviderUsage,
): PluginProviderUsageCacheEntry {
  const entry = { data, fetchedAt: Date.now() }
  pluginUsageCache.set(pluginUsageCacheKey(providerId, accountKey), entry)
  return entry
}

/** 清除某个供应商（或其中某个账号）的用量缓存：登录、退出或账号变化后使用。 */
export function clearPluginProviderUsageCache(providerId?: string, accountKey?: string): void {
  if (!providerId) {
    pluginUsageCache.clear()
    return
  }
  if (accountKey) {
    pluginUsageCache.delete(pluginUsageCacheKey(providerId, accountKey))
    return
  }
  const prefix = `${providerId}\0`
  for (const key of pluginUsageCache.keys()) {
    if (key.startsWith(prefix)) pluginUsageCache.delete(key)
  }
}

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

export interface CheckinCopy {
  /** 开关/设置项名称。 */
  auto: string
  /** 单账号立即操作按钮。 */
  action: string
  /** 失败后的重试按钮。 */
  retry: string
  /** 批量操作按钮。 */
  all: string
  /** 今日已完成的状态文案。 */
  todayDone: string
  /** 今日尚未操作的状态文案。 */
  pending: string
  /** 动作动词：签到 / 领取。 */
  verb: string
}

/**
 * ZCode（智谱）没有传统每日签到；其插件 checkin 实际是领取 ZCode 限时赠送计划，
 * 界面按实际动作展示，避免把赠送计划领取误标成签到。
 */
export function checkinCopy(providerId?: string): CheckinCopy {
  if (providerId === 'zcode') {
    return {
      auto: '每日自动领取赠送计划',
      action: '领取赠送计划',
      retry: '重试领取',
      all: '全部领取',
      todayDone: '今日已领取赠送计划',
      pending: '今日尚未领取赠送计划',
      verb: '领取',
    }
  }
  // 商汤小浣熊的每日积分需在小浣熊客户端或网页版手动领取并完成人机验证，
  // 插件签到钩子只能确认是否待领取，不能代为领取。
  if (providerId === 'raccoon') {
    return {
      auto: '每日自动检查积分',
      action: '查看领取状态',
      retry: '重新查看',
      all: '全部查看',
      todayDone: '今日积分已领取',
      pending: '今日积分尚未领取',
      verb: '领取',
    }
  }
  return {
    auto: '每日自动签到',
    action: '签到',
    retry: '重试签到',
    all: '全部签到',
    todayDone: '今日已签到',
    pending: '今日尚未签到',
    verb: '签到',
  }
}

/** 插件卡片操作（如“领取每日积分”）的中文标签，缺省回退英文标签。 */
export function localizedActionLabel(action: PluginProviderUsageAction): string {
  return action.labels?.zh?.trim() || action.label.trim()
}

/** 插件卡片操作返回的说明文案，优先取中文版本。 */
export function localizedActionMessage(result: PluginProviderActionResult): string {
  return result.messages?.zh?.trim() || result.message?.trim() || ''
}

export function isCheckinDone(record: PluginProviderCheckinRecord | null | undefined): boolean {
  return record?.outcome === 'claimed' || record?.outcome === 'done'
}

export function checkinSummary(
  record: PluginProviderCheckinRecord,
  providerId?: string,
): {
  label: string
  tone: 'ok' | 'warn' | 'error'
} {
  const message = record.message.trim()
  const copy = checkinCopy(providerId)
  const giftClaim = providerId === 'zcode'
  const raccoon = providerId === 'raccoon'
  switch (record.outcome) {
    case 'claimed':
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? ` · 连续 ${record.streak} 天` : ''
      return { label: `${copy.todayDone}${credit}${streak}`, tone: 'ok' }
    }
    case 'ineligible':
      return {
        label: message ? `当前不可${copy.verb}：${message}` : `当前不可${copy.verb}`,
        tone: 'warn',
      }
    case 'inactive': {
      if (giftClaim) {
        return {
          label:
            !message || message === 'no ZCode gift plan to claim'
              ? '当前没有可领取的 ZCode 赠送计划'
              : `当前无可领取的赠送计划：${message}`,
          tone: 'warn',
        }
      }
      if (raccoon) {
        return {
          label: message ? `当前无可领取积分：${message}` : '当前无可领取积分',
          tone: 'warn',
        }
      }
      return {
        label: message ? `当前无签到活动：${message}` : '当前无签到活动',
        tone: 'warn',
      }
    }
    case 'captcha':
      if (raccoon) {
        return {
          label: '今日每日积分待领取，请在小浣熊网页版或客户端领取',
          tone: 'warn',
        }
      }
      return {
        label: message
          ? `需要验证码：${message}`
          : `需要验证码，请${giftClaim ? '在 ZCode 客户端' : '在供应商页面'}${copy.verb}`,
        tone: 'warn',
      }
    case 'action_required':
      return {
        label: message
          ? `${giftClaim ? '需在 ZCode 客户端领取' : '需在供应商页面完成'}：${message}`
          : giftClaim
            ? '需在 ZCode 客户端完成领取'
            : '需在供应商页面完成签到',
        tone: 'warn',
      }
    default:
      return { label: message ? `${copy.verb}失败：${message}` : `${copy.verb}失败`, tone: 'error' }
  }
}

export function notifyCatalogCheckin(
  showToast: (tone: 'success' | 'info' | 'warn' | 'error', message: string) => void,
  providerName: string,
  record: PluginProviderCheckinRecord | null | undefined,
  single: boolean,
  providerId?: string,
) {
  const copy = checkinCopy(providerId)
  const giftClaim = providerId === 'zcode'
  const raccoon = providerId === 'raccoon'
  if (!record) {
    showToast(
      single ? 'info' : 'success',
      single ? `${providerName} 已提交${copy.verb}` : `${providerName} ${copy.verb}完成`,
    )
    return
  }
  switch (record.outcome) {
    case 'claimed': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      const streak = record.streak > 0 ? `，连续 ${record.streak} 天` : ''
      showToast('success', `${copy.verb}成功${credit}${streak}`)
      return
    }
    case 'done': {
      const credit = record.credit > 0 ? ` +${formatNumber(record.credit)}` : ''
      showToast('info', `今日已${copy.verb}${credit}`)
      return
    }
    case 'ineligible':
      showToast(
        'info',
        record.message ? `当前不可${copy.verb}：${record.message}` : `当前不可${copy.verb}`,
      )
      return
    case 'inactive':
      if (giftClaim) {
        showToast(
          'info',
          !record.message || record.message === 'no ZCode gift plan to claim'
            ? '当前没有可领取的 ZCode 赠送计划'
            : `当前无可领取的赠送计划：${record.message}`,
        )
        return
      }
      if (raccoon) {
        showToast(
          'info',
          record.message ? `当前无可领取积分：${record.message}` : '当前无可领取积分',
        )
        return
      }
      showToast('info', record.message ? `当前无签到活动：${record.message}` : '当前无签到活动')
      return
    case 'captcha':
      if (raccoon) {
        showToast('warn', '今日每日积分待领取，请在小浣熊网页版或客户端领取')
        return
      }
      showToast(
        'warn',
        record.message
          ? `${copy.verb}需要验证码：${record.message}`
          : `${copy.verb}需要验证码，请在供应商页面完成${copy.verb}`,
      )
      return
    case 'action_required':
      showToast(
        'warn',
        record.message
          ? `${giftClaim ? '需在 ZCode 客户端领取' : `需在供应商页面完成${copy.verb}`}：${record.message}`
          : giftClaim
            ? '需在 ZCode 客户端完成领取'
            : `需在供应商页面完成${copy.verb}`,
      )
      return
    default:
      showToast('error', record.message ? `${copy.verb}失败：${record.message}` : `${copy.verb}失败`)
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