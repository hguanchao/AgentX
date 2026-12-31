import { useEffect, useState } from 'react'
import {
  cachedGatewayBaseUrl,
  resolveGatewayBaseUrl,
  type AuthMode,
} from '@/api/client'

interface FaviconProvider {
  id: string
  baseUrl: string
  authMode: AuthMode
}

/**
 * Resolves an API provider's cached website icon URL. The image is preloaded
 * before being returned so a missing or failed icon never shows a broken
 * image; callers keep their letter fallback until a real icon is ready.
 */
export function useProviderFavicon(
  provider: FaviconProvider | null | undefined,
  refreshKey = 0,
): string | null {
  const [gatewayBase, setGatewayBase] = useState<string | null>(() => cachedGatewayBaseUrl())
  const [src, setSrc] = useState<string | null>(null)

  const providerId = provider?.id ?? ''
  const baseUrl = provider?.baseUrl ?? ''
  const eligible = Boolean(
    provider &&
      provider.authMode !== 'subscription' &&
      providerId.trim() &&
      baseUrl.trim(),
  )

  useEffect(() => {
    if (gatewayBase) return
    let cancelled = false
    resolveGatewayBaseUrl()
      .then((value) => {
        if (!cancelled) setGatewayBase(value)
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [gatewayBase])

  useEffect(() => {
    setSrc(null)
    if (!eligible || !gatewayBase) return
    const params = new URLSearchParams({ v: baseUrl })
    if (refreshKey > 0) {
      params.set('refresh', '1')
      params.set('r', String(refreshKey))
    }
    const url = `${gatewayBase}/api/providers/${encodeURIComponent(providerId)}/favicon?${params.toString()}`
    const image = new Image()
    let cancelled = false
    image.onload = () => {
      if (!cancelled) setSrc(url)
    }
    image.onerror = () => {
      if (!cancelled) setSrc(null)
    }
    image.src = url
    return () => {
      cancelled = true
      image.onload = null
      image.onerror = null
    }
  }, [eligible, gatewayBase, providerId, baseUrl, refreshKey])

  return src
}
