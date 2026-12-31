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

/** Loads the bundled models.dev index once before the app renders. */
export function loadModelsDevCatalog(): Promise<void> {
  if (loadPromise) return loadPromise
  loadPromise = fetch('/models-dev.json')
    .then((response) => (response.ok ? response.json() : null))
    .then((data: ModelsDevIndex | null) => {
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
