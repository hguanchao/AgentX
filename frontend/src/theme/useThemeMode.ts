import { useCallback, useEffect, useState } from 'react'
import type { ThemeMode } from '@/types'
import { applyTheme, commitTheme, readStoredTheme, resolveTheme, watchSystemTheme } from './theme'

interface ThemeModeController {
  mode: ThemeMode
  setMode: (mode: ThemeMode) => void
}

export function useThemeMode(): ThemeModeController {
  const [mode, setModeState] = useState<ThemeMode>(() => readStoredTheme())

  // Sync the DOM once on mount; the inline boot script already applied the persisted mode.
  useEffect(() => {
    applyTheme(resolveTheme(mode))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // In system mode, follow OS appearance changes live.
  useEffect(() => {
    if (mode !== 'system') return
    return watchSystemTheme(() => commitTheme('system'))
  }, [mode])

  const setMode = useCallback((next: ThemeMode) => {
    setModeState(next)
    commitTheme(next)
  }, [])

  return { mode, setMode }
}