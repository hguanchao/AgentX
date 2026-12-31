const compactFormatter = new Intl.NumberFormat('zh-CN', {
  notation: 'compact',
  maximumFractionDigits: 1,
})

const integerFormatter = new Intl.NumberFormat('zh-CN')

export function formatCompact(value: number): string {
  return compactFormatter.format(value)
}

export function formatInteger(value: number): string {
  return integerFormatter.format(Math.round(value))
}

export function formatShare(value: number): string {
  if (!Number.isFinite(value)) return '0%'
  if (value > 0 && value < 0.05) return '<0.1%'
  if (value >= 99.95) return '100%'
  if (value >= 10) {
    const rounded = Math.round(value * 10) / 10
    return `${Number.isInteger(rounded) ? rounded.toFixed(0) : rounded.toFixed(1)}%`
  }
  return `${value.toFixed(1)}%`
}

export function formatDuration(ms: number): { value: string; unit: string } {
  if (!Number.isFinite(ms) || ms <= 0) return { value: '0', unit: 'ms' }
  if (ms < 1000) return { value: formatInteger(ms), unit: 'ms' }
  if (ms < 10_000) return { value: (ms / 1000).toFixed(2), unit: 's' }
  return { value: (ms / 1000).toFixed(1), unit: 's' }
}

export interface Throughput {
  value: string
  unit: string
}

export function formatThroughput(
  completionTokens: number,
  successDurationMs: number,
): Throughput | null {
  if (completionTokens <= 0 || successDurationMs <= 0) return null
  const speed = completionTokens / (successDurationMs / 1000)
  const value =
    speed >= 100
      ? formatInteger(speed)
      : speed >= 10
        ? speed.toFixed(1)
        : speed.toFixed(2)
  return { value, unit: 'token/秒' }
}

export function formatLocalDate(ms: number): string {
  const date = new Date(ms)
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日`
}

export function formatDateKey(dateKey: string): string {
  const [year, month, day] = dateKey.split('-')
  if (!year || !month || !day) return dateKey
  return `${year}年${Number(month)}月${Number(day)}日`
}
export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value))
}