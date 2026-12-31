import { useState, type ReactNode } from 'react'
import { Puzzle } from 'lucide-react'
import { resolvePluginIcon } from '@/utils/pluginIcons'

interface PluginIconProps {
  /** Registry icon value: bundled icon name, https URL or data URI. */
  icon?: string | null
  size?: number
  strokeWidth?: number
  /** Drawn when there is no icon or the picture fails to load. */
  fallback?: ReactNode
}

/** Vendor logo for a plugin or plugin provider, falling back to a generic mark. */
export function PluginIcon({ icon, size = 14, strokeWidth = 1.8, fallback }: PluginIconProps) {
  const resolved = resolvePluginIcon(icon)
  const [failedSrc, setFailedSrc] = useState<string | null>(null)
  const src = resolved?.src ?? null
  if (!src || failedSrc === src) {
    return <>{fallback ?? <Puzzle size={size} strokeWidth={strokeWidth} aria-hidden="true" />}</>
  }
  return (
    <img
      src={src}
      alt=""
      loading="lazy"
      draggable={false}
      referrerPolicy="no-referrer"
      onError={() => setFailedSrc(src)}
    />
  )
}
