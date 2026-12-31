import type { Protocol } from '@/types'

/** 去掉首尾空白与末尾斜杠；缺少协议头时按 https 处理，并统一小写协议名。 */
function normalizeTypedUrl(raw: string): string {
  const trimmed = raw.trim()
  if (!trimmed) return ''
  const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)
    ? trimmed.replace(/^(?:https?:\/\/)*(https?)(?=:\/\/)/i, (_, scheme: string) => scheme.toLowerCase())
    : `https://${trimmed}`
  return withScheme.replace(/\/+$/, '')
}

/**
 * 根据在任一协议输入框里填写的 Base URL，推导出目标协议应使用的 Base URL。
 * 规则参考 Magpie 的 respellURL：
 * - Anthropic 使用根地址（去掉末尾 /v1）
 * - Gemini 使用 /v1beta（/v1 转为 /v1beta，纯域名补 /v1beta）
 * - OpenAI Chat 与 Responses 使用 /v1（已带版本路径或其他路径时保持原样）
 */
export function baseUrlForProtocol(raw: string, target: Protocol): string {
  const url = normalizeTypedUrl(raw)
  if (!url) return ''
  if (target === 'anthropic') return url.replace(/\/v1$/, '')
  if (target === 'gemini') {
    if (/^https?:\/\/[^/]+\/v1$/.test(url)) return `${url}beta`
    if (/^https?:\/\/[^/]+$/.test(url)) return `${url}/v1beta`
    return url
  }
  if (/\/v\d+[a-z]*$/.test(url) || !/^https?:\/\/[^/]+$/.test(url)) return url
  return `${url}/v1`
}
