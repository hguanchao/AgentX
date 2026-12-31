import type { ThemeMode } from '@/types'
import { prefersReducedMotion } from '@/utils/motion'

export type ResolvedTheme = 'light' | 'dark'

export const THEME_STORAGE_KEY = 'agentx.theme'
const DARK_MEDIA_QUERY = '(prefers-color-scheme: dark)'

export function isThemeMode(value: unknown): value is ThemeMode {
  return value === 'system' || value === 'light' || value === 'dark'
}

export function readStoredTheme(): ThemeMode {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY)
    return isThemeMode(stored) ? stored : 'system'
  } catch {
    return 'system'
  }
}

function writeStoredTheme(mode: ThemeMode): void {
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, mode)
  } catch {
    // Storage may be unavailable in restricted webviews; the theme still applies for this session.
  }
}

function prefersDark(): boolean {
  return window.matchMedia(DARK_MEDIA_QUERY).matches
}

export function resolveTheme(mode: ThemeMode): ResolvedTheme {
  if (mode === 'system') return prefersDark() ? 'dark' : 'light'
  return mode
}

export function applyTheme(theme: ResolvedTheme): void {
  const root = document.documentElement
  root.dataset.theme = theme
  root.style.colorScheme = theme
}

/** Persists the selected mode, resolves it, and cross-fades the DOM when motion is allowed. */
export function commitTheme(mode: ThemeMode): void {
  writeStoredTheme(mode)
  const next = resolveTheme(mode)
  if (document.documentElement.dataset.theme === next) return

  const reduceMotion = prefersReducedMotion()
  if (!reduceMotion && typeof document.startViewTransition === 'function') {
    const transition = document.startViewTransition(() => applyTheme(next))
    // Hidden documents skip the transition and reject `ready`; swallow it so switching themes never logs noise.
    void transition.ready.catch(() => undefined)
    void transition.finished.catch(() => undefined)
  } else {
    applyTheme(next)
  }
}

export function watchSystemTheme(onChange: () => void): () => void {
  const media = window.matchMedia(DARK_MEDIA_QUERY)
  media.addEventListener('change', onChange)
  return () => media.removeEventListener('change', onChange)
}