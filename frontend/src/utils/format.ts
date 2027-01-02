/** Formats a USD amount as `$1,318.4` (at most two decimals, no trailing zeros). */
export function formatUsd(amount: number): string {
  if (!Number.isFinite(amount)) return '$0'
  const formatted = new Intl.NumberFormat('en-US', {
    minimumFractionDigits: 0,
    maximumFractionDigits: 2,
  }).format(Math.abs(amount))
  return `${amount < 0 ? '-' : ''}$${formatted}`
}

/** Formats a Unix millisecond timestamp as `MM/DD HH:mm` in local time. */
export function formatTime(ms?: number | null): string {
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
