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
