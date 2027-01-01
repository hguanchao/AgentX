export interface HeaderRow {
  key: number
  name: string
  value: string
}

export type ProviderAdvancedResult<T> =
  | { ok: true; value: T }
  | { ok: false; error: string }

const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/
const HEADER_VALUE_RE = /^[\t\x20-\x7E]*$/
const RESERVED_EXTRA_KEYS = new Set([
  'model',
  'messages',
  'input',
  'contents',
  'system',
  'systeminstruction',
  'system_instruction',
  'instructions',
  'tools',
  'stream',
  'stream_options',
])

export function collectHeaders(
  rows: HeaderRow[],
): ProviderAdvancedResult<Record<string, string>> {
  const headers: Record<string, string> = {}
  const seen = new Set<string>()
  for (const row of rows) {
    const name = row.name.trim()
    const value = row.value.trim()
    if (!name && !value) continue
    if (!name) return { ok: false, error: '请求头名称不能为空' }
    if (!HEADER_NAME_RE.test(name)) return { ok: false, error: `请求头名称「${name}」格式无效` }
    if (!HEADER_VALUE_RE.test(value)) {
      return { ok: false, error: `请求头「${name}」的值包含不支持的字符` }
    }
    const lower = name.toLowerCase()
    if (seen.has(lower)) return { ok: false, error: `请求头「${name}」重复` }
    seen.add(lower)
    headers[name] = value
  }
  return { ok: true, value: headers }
}

export function collectExtraBody(text: string): ProviderAdvancedResult<Record<string, unknown>> {
  const trimmed = text.trim()
  if (!trimmed) return { ok: true, value: {} }
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    return { ok: false, error: '额外请求体 JSON 格式无效' }
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return { ok: false, error: '额外请求体必须是 JSON 对象' }
  }
  const out: Record<string, unknown> = {}
  for (const [rawKey, value] of Object.entries(parsed as Record<string, unknown>)) {
    const forced = rawKey.startsWith('!')
    const key = (forced ? rawKey.slice(1) : rawKey).trim()
    if (!key) return { ok: false, error: '额外请求体字段名不能为空' }
    if (RESERVED_EXTRA_KEYS.has(key.toLowerCase())) {
      return { ok: false, error: `额外请求体不能包含受控字段「${key}」` }
    }
    out[forced ? `!${key}` : key] = value
  }
  return { ok: true, value: out }
}

export function formatExtraBody(extra: Record<string, unknown> | undefined): string {
  return extra && Object.keys(extra).length > 0 ? JSON.stringify(extra, null, 2) : ''
}

export function rowsFromHeaders(
  headers: Record<string, string> | undefined,
  nextKey: () => number,
): HeaderRow[] {
  return Object.entries(headers ?? {}).map(([name, value]) => ({
    key: nextKey(),
    name,
    value,
  }))
}
