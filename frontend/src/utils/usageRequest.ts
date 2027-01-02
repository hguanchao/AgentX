import type { PluginProviderInfo, PublicProvider, UsageRecord } from '@/api/client'
import { PROTOCOL_LABELS } from '@/constants/protocols'
import { formatDuration, formatThroughput } from '@/utils/usage'

export interface RequestProviderMeta {
  name: string
  protocol: PublicProvider['protocol'] | null
  accent: string
  removed: boolean
}

export interface RequestCostInfo {
  value: number
  priceInput: number | null
  priceOutput: number | null
}

const PLUGIN_PROTOCOLS: Record<
  string,
  { protocol: PublicProvider['protocol']; label: string }
> = {
  anthropic: { protocol: 'anthropic', label: 'Anthropic' },
  responses: { protocol: 'responses', label: 'Responses' },
  chat: { protocol: 'openai', label: 'Chat' },
}

/** 把插件虚拟供应商 ID（plugin-{providerId}-{proto}）映射回真实插件供应商名称与协议。 */
export function pluginUsageMeta(
  providerId: string,
  pluginProviders: PluginProviderInfo[],
): { name: string; protocol: PublicProvider['protocol']; accent: string } | null {
  if (!providerId.startsWith('plugin-')) return null
  for (const provider of pluginProviders) {
    const prefix = `plugin-${provider.id}-`
    if (!providerId.startsWith(prefix)) continue
    const protoKey = providerId.slice(prefix.length)
    const proto = PLUGIN_PROTOCOLS[protoKey]
    if (!proto) continue
    const protocols = new Set(
      provider.models
        .map((model) => model.protocol)
        .filter((value) => Boolean(PLUGIN_PROTOCOLS[value])),
    )
    const multi = protocols.size > 1
    return {
      name: multi ? `${provider.name} · ${proto.label}` : provider.name,
      protocol: proto.protocol,
      accent: '#6E73F7',
    }
  }
  return null
}

export function requestProviderMeta(
  providerId: string,
  providers: PublicProvider[],
  pluginProviders: PluginProviderInfo[],
): RequestProviderMeta {
  const own = providers.find((provider) => provider.id === providerId)
  if (own) {
    return {
      name: own.name,
      protocol: own.protocol,
      accent: own.accent,
      removed: false,
    }
  }
  const plugin = pluginUsageMeta(providerId, pluginProviders)
  if (plugin) return { ...plugin, removed: false }
  return { name: providerId, protocol: null, accent: 'var(--ax-text-color-secondary)', removed: true }
}

export function protocolLabel(protocol: PublicProvider['protocol'] | null): string | null {
  return protocol ? PROTOCOL_LABELS[protocol] : null
}

export function protocolName(protocol: string | null | undefined): string | null {
  if (!protocol) return null
  return PROTOCOL_LABELS[protocol as keyof typeof PROTOCOL_LABELS] ?? protocol
}

/**
 * 请求实际协议：新记录使用后端记录的入站/上游协议，发生自动转换时展示为
 * `入站 → 上游`；旧记录回退到供应商当前配置协议。
 */
export function requestProtocolText(
  record: Pick<UsageRecord, 'inboundProtocol' | 'upstreamProtocol'>,
  fallback?: PublicProvider['protocol'] | null,
): string | null {
  const inbound = protocolName(record.inboundProtocol)
  const upstream = protocolName(record.upstreamProtocol)
  if (inbound && upstream) return inbound === upstream ? upstream : `${inbound} → ${upstream}`
  return upstream ?? inbound ?? protocolLabel(fallback ?? null)
}

const REASONING_EFFORT_LABELS: Record<string, string> = {
  none: '关闭',
  off: '关闭',
  minimal: '最低',
  low: '低',
  medium: '中',
  high: '高',
  xhigh: '最高',
  max: '最高',
}

/** 请求实际使用的推理强度文案；旧记录或未指定时返回 null。 */
export function requestReasoningEffortText(
  record: Pick<UsageRecord, 'reasoningEffort'>,
): string | null {
  const value = record.reasoningEffort?.trim()
  if (!value) return null
  return REASONING_EFFORT_LABELS[value.toLowerCase()] ?? value
}

/** 按当前模型配置中的每百万 Token 单价估算费用（USD）；未配置时返回 null。 */
export function estimateRequestCost(
  record: UsageRecord,
  providers: PublicProvider[],
): RequestCostInfo | null {
  const provider = providers.find((item) => item.id === record.providerId)
  if (!provider) return null
  const strippedModel = record.model.startsWith(`${provider.id}/`)
    ? record.model.slice(provider.id.length + 1)
    : record.model
  const candidates = [
    record.model,
    strippedModel,
    record.upstreamModel,
    provider.modelMap?.[record.model],
    provider.modelMap?.[strippedModel],
    provider.modelMap?.[record.upstreamModel],
  ].filter((value): value is string => Boolean(value))
  const settings = candidates
    .map((candidate) => provider.modelSettings?.[candidate])
    .find((value) => Boolean(value))
  if (!settings || (settings.priceInput == null && settings.priceOutput == null)) return null
  const priceInput = settings.priceInput ?? 0
  const priceOutput = settings.priceOutput ?? 0
  const value =
    (record.promptTokens * priceInput + record.completionTokens * priceOutput) / 1_000_000
  return { value, priceInput: settings.priceInput ?? null, priceOutput: settings.priceOutput ?? null }
}

export function formatCost(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '$0'
  if (value >= 1) return `$${value.toFixed(2)}`
  if (value >= 0.01) return `$${value.toFixed(4)}`
  return `$${value.toFixed(6).replace(/0+$/, '').replace(/\.$/, '')}`
}

function pad2(value: number): string {
  return String(value).padStart(2, '0')
}

export function formatRequestTime(timestampMs: number): string {
  const date = new Date(timestampMs)
  return `${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`
}

export function formatRequestShortDate(timestampMs: number): string {
  const date = new Date(timestampMs)
  return `${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`
}

export function formatRequestDateTime(timestampMs: number): string {
  const date = new Date(timestampMs)
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())} ${pad2(
    date.getHours(),
  )}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`
}

export function formatRequestDuration(durationMs: number): string {
  const duration = formatDuration(durationMs)
  return `${duration.value} ${duration.unit}`
}

export function formatRequestSpeed(completionTokens: number, durationMs: number): string {
  const throughput = formatThroughput(completionTokens, durationMs)
  return throughput ? `${throughput.value} ${throughput.unit}` : '—'
}

export function requestCacheHitRate(record: UsageRecord): number | null {
  if (record.promptTokens <= 0) return null
  return Math.min(100, (record.cacheReadTokens / record.promptTokens) * 100)
}
