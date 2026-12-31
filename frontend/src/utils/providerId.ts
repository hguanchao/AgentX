import { pinyin } from 'pinyin-pro'

const PROVIDER_ID_MAX_LENGTH = 64

/** Lowercase ASCII slug for a provider ID; Chinese names are romanized to pinyin first. */
export function slugProviderId(name: string): string {
  const raw = name.trim()
  if (!raw) return ''
  const romanized = pinyin(raw, { toneType: 'none', type: 'array', nonZh: 'consecutive' }).join(
    ' ',
  )
  return romanized
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean)
    .join('-')
}

/** Derive a unique provider ID from the display name (`-2`, `-3` … when taken). */
export function deriveProviderId(name: string, existingIds: Iterable<string>): string {
  const taken = new Set(existingIds)
  const rawSlug = slugProviderId(name) || 'provider'
  const bounded = (value: string) => value.slice(0, PROVIDER_ID_MAX_LENGTH).replace(/-+$/g, '')
  const base = bounded(rawSlug) || 'provider'
  if (!taken.has(base)) return base
  for (let suffix = 2; suffix < 10_000; suffix += 1) {
    const tail = `-${suffix}`
    const candidate = `${base.slice(0, PROVIDER_ID_MAX_LENGTH - tail.length).replace(/-+$/g, '')}${tail}`
    if (!taken.has(candidate)) return candidate
  }
  return 'provider'
}
