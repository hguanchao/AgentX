// Bundled vendor logos used by AgentX's built-in subscription provider
// adapters. Provider-supplied data/https icons still take precedence.
import type { PluginProviderInfo } from '@/api/client'

const PLUGIN_ICON_FILES: Record<string, 'svg' | 'png'> = {
  'workbuddy-color': 'svg',
  'qoder': 'svg',
  'huawei-color': 'svg',
  'sensenova-color': 'svg',
  'zcode': 'png',
  'muse': 'svg',
}

interface ResolvedPluginIcon {
  src: string
  /** 'bundled' | 'remote' | 'data' */
  kind: 'bundled' | 'remote' | 'data'
}

/** Resolves a provider icon value (bundled name, https URL or data URI) to a picture URL. */
export function resolvePluginIcon(icon: string | null | undefined): ResolvedPluginIcon | null {
  const raw = (icon ?? '').trim()
  if (!raw) return null
  if (raw.startsWith('data:image/')) return { src: raw, kind: 'data' }
  if (/^https?:\/\//i.test(raw)) return { src: raw, kind: 'remote' }
  const extension = PLUGIN_ICON_FILES[raw]
  if (!extension) return null
  return { src: `/plugin-icons/${raw}.${extension}`, kind: 'bundled' }
}

function isLocalPluginSpec(spec: string): boolean {
  const trimmed = spec.trim()
  return (
    /^[a-zA-Z]:[\\/]/.test(trimmed) ||
    trimmed.startsWith('\\\\') ||
    trimmed.startsWith('/') ||
    trimmed.startsWith('./') ||
    trimmed.startsWith('../') ||
    trimmed.includes('\\') ||
    trimmed.includes('/node_modules/') ||
    trimmed.includes('\\node_modules\\')
  )
}

/** `@magpie-community/opencode-zcode-auth@0.1.93` → `@magpie-community/opencode-zcode-auth`. */
export function pluginSpecPackage(spec: string): string {
  const trimmed = spec.trim()
  if (isLocalPluginSpec(trimmed)) {
    const normalized = trimmed.replace(/\\/g, '/')
    const marker = '/node_modules/'
    const markerAt = normalized.lastIndexOf(marker)
    const tail = markerAt >= 0 ? normalized.slice(markerAt + marker.length) : normalized
    const parts = tail.split('/').filter((part) => part && part !== '.')
    const [scope, name] = parts
    if (scope && name && scope.startsWith('@')) return `${scope}/${name}`
    return parts[parts.length - 1] ?? trimmed
  }
  if (trimmed.startsWith('@')) {
    const versionAt = trimmed.indexOf('@', 1)
    return versionAt > 0 ? trimmed.slice(0, versionAt) : trimmed
  }
  const versionAt = trimmed.indexOf('@')
  return versionAt > 0 ? trimmed.slice(0, versionAt) : trimmed
}

/** Bundled logos for AgentX's built-in subscription provider adapters. */
const BUILTIN_PROVIDER_ICONS: Record<string, string> = {
  '@magpie-community/opencode-workbuddy-auth': 'workbuddy-color',
  '@magpie-community/opencode-qoder-auth': 'qoder',
  '@magpie-community/opencode-codearts-auth': 'huawei-color',
  '@magpie-community/opencode-sensenova-auth': 'sensenova-color',
  '@magpie-community/opencode-zcode-auth': 'zcode',
  '@agentx/opencode-muse-auth': 'muse',
}

/**
 * The picture for a provider: what the adapter itself provides (URL, data URI
 * or bundled icon name), else the bundled logo for AgentX's built-in adapters.
 */
export function providerIconValue(
  provider: Pick<PluginProviderInfo, 'icon' | 'spec'>,
): string | null {
  const own = provider.icon.trim()
  if (own && resolvePluginIcon(own)) return own
  const pkg = pluginSpecPackage(provider.spec)
  const builtin = BUILTIN_PROVIDER_ICONS[pkg]
  if (builtin) return builtin
  return own || null
}
