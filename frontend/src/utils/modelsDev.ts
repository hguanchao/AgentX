import type { ModelKind } from './modelGroups'

export interface ModelsDevMeta {
  name?: string
  maker?: string
  kind?: ModelKind
  context?: number
  maxOutput?: number
  priceInput?: number
  priceOutput?: number
  inputTypes?: string[]
  capabilities?: string[]
  reasoningEfforts?: string[]
}

type CatalogMap = Record<string, ModelsDevMeta>
interface ModelsDevIndex {
  version?: string
  models?: CatalogMap
  bare?: CatalogMap
}

let exact: CatalogMap = {}
let bare: CatalogMap = {}
let loadPromise: Promise<void> | null = null

async function fetchModelsDevIndex(): Promise<ModelsDevIndex | null> {
  const response = await fetch('/models-dev.json.gz')
  if (!response.ok) return null
  const buffer = await response.arrayBuffer()
  const bytes = new Uint8Array(buffer)
  // The static asset is stored gzip-compressed; if a host serves it already
  // decoded (Content-Encoding), fall back to parsing the JSON text directly.
  if (bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b) {
    if (typeof DecompressionStream === 'undefined') return null
    const stream = new Blob([buffer]).stream().pipeThrough(new DecompressionStream('gzip'))
    return (await new Response(stream).json()) as ModelsDevIndex
  }
  return JSON.parse(new TextDecoder().decode(bytes)) as ModelsDevIndex
}

/** Loads the bundled models.dev index once before the app renders. */
export function loadModelsDevCatalog(): Promise<void> {
  if (loadPromise) return loadPromise
  loadPromise = fetchModelsDevIndex()
    .then((data) => {
      if (!data) return
      exact = data.models ?? {}
      bare = data.bare ?? {}
    })
    .catch(() => {
      // The catalog is best-effort; local rules remain as a fallback.
    })
  return loadPromise
}

export function lookupModelsDev(rawId: string): ModelsDevMeta | null {
  const id = rawId.trim().toLowerCase()
  if (!id) return null
  if (exact[id]) return exact[id]
  const slash = id.lastIndexOf('/')
  const name = slash >= 0 ? id.slice(slash + 1) : id
  return bare[name] ?? (name !== id ? exact[name] : undefined) ?? null
}
