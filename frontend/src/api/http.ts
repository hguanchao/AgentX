let cachedBaseUrl: string | null = null

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

/** Resolves the embedded gateway base URL exposed by the Tauri desktop shell. */
async function resolveBaseUrl(): Promise<string> {
  if (cachedBaseUrl !== null) return cachedBaseUrl
  if (!isTauri()) {
    throw new Error('AgentX 控制台仅支持桌面应用，请通过 pnpm desktop dev 启动')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  cachedBaseUrl = await invoke<string>('gateway_base_url')
  return cachedBaseUrl
}

/** Gateway base URL if it has already been resolved. */
export function cachedGatewayBaseUrl(): string | null {
  return cachedBaseUrl
}

/** Resolves the embedded gateway base URL (for media URLs such as provider icons). */
export function resolveGatewayBaseUrl(): Promise<string> {
  return resolveBaseUrl()
}

/** JSON fetch against the embedded gateway with timeout and error text extraction. */
export async function apiFetch<T>(
  path: string,
  init?: RequestInit,
  timeoutMs = 10_000,
): Promise<T> {
  const base = await resolveBaseUrl()
  const response = await fetch(`${base}${path}`, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...init?.headers,
    },
    signal: AbortSignal.timeout(timeoutMs),
  })

  if (!response.ok) {
    const text = await response.text()
    let message = `HTTP ${response.status}`
    try {
      const parsed = JSON.parse(text) as { error?: string }
      if (parsed.error) message = parsed.error
    } catch {
      if (text) message = text
    }
    throw new Error(message)
  }

  if (response.status === 204) return undefined as T
  return (await response.json()) as T
}
