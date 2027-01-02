// Model-family grouping shared by the standard provider dialog and the
// built-in subscription provider dialog.

import { lookupModelsDev } from './modelsDev'

const MAKER_PREFIXES: Array<[string, string]> = [
  ['claude', 'Anthropic'],
  ['gpt', 'OpenAI'],
  ['o1', 'OpenAI'],
  ['o3', 'OpenAI'],
  ['o4', 'OpenAI'],
  ['codex', 'OpenAI'],
  ['gemini', 'Google'],
  ['gemma', 'Google'],
  ['deepseek', 'DeepSeek'],
  ['grok', 'xAI'],
  ['qwen', 'Qwen'],
  ['qwq', 'Qwen'],
  ['hunyuan', '腾讯混元'],
  ['hy', '腾讯混元'],
  ['kling', '可灵'],
  ['kuaishou', '可灵'],
  ['kimi', 'Moonshot AI'],
  ['moonshot', 'Moonshot AI'],
  ['glm', 'Zhipu'],
  ['mistral', 'Mistral'],
  ['codestral', 'Mistral'],
  ['devstral', 'Mistral'],
  ['magistral', 'Mistral'],
  ['minimax', 'MiniMax'],
  ['mimo', 'Xiaomi'],
  ['xiaomi', 'Xiaomi'],
  ['step', 'StepFun'],
  ['sensenova', 'SenseNova'],
  ['raccoon', 'Raccoon'],
]

const MAKER_VENDORS: Record<string, string> = {
  anthropic: 'Anthropic',
  openai: 'OpenAI',
  google: 'Google',
  deepseek: 'DeepSeek',
  xai: 'xAI',
  moonshot: 'Moonshot AI',
  moonshotai: 'Moonshot AI',
  zai: 'Zhipu',
  qwen: 'Qwen',
  hunyuan: '腾讯混元',
  tencent: '腾讯混元',
  kling: '可灵',
  kuaishou: '可灵',
  mistral: 'Mistral',
  minimax: 'MiniMax',
}

const GROUP_ORDER = [...new Set(MAKER_PREFIXES.map(([, group]) => group)), '其他']

function normalizeModelId(rawId: string): string {
  let id = rawId.trim().toLowerCase()
  const slash = id.lastIndexOf('/')
  if (slash >= 0) id = id.slice(slash + 1)
  id = id.replace(/^(?:global|us-gov|us|eu|apac|jp|au|ca|in)\./, '')
  // 商汤小浣熊的目录模型带 sn- 前缀，归属厂商与裸模型 ID 相同。
  if (id.startsWith('sn-')) id = id.slice(3)
  return id
}

export function modelGroupFor(rawId: string): string {
  const normalized = normalizeModelId(rawId)
  const catalog = lookupModelsDev(rawId) ?? lookupModelsDev(normalized)
  if (catalog?.maker) return catalog.maker
  const vendor = /^([a-z0-9]+)\./.exec(normalized)?.[1]
  if (vendor && vendor in MAKER_VENDORS) {
    return MAKER_VENDORS[vendor] ?? '其他'
  }
  for (const [prefix, group] of MAKER_PREFIXES) {
    if (normalized.startsWith(prefix)) return group
  }
  return '其他'
}

export function groupRank(group: string): number {
  const index = GROUP_ORDER.indexOf(group)
  return index === -1 ? GROUP_ORDER.length : index
}

export type ModelKind = 'text' | 'image' | 'video' | 'audio' | 'embedding' | 'other'

export const MODEL_KIND_ORDER: ModelKind[] = [
  'text',
  'image',
  'video',
  'audio',
  'embedding',
  'other',
]

export const MODEL_KIND_LABELS: Record<ModelKind, string> = {
  text: '文本模型',
  image: '生图模型',
  video: '视频模型',
  audio: '语音模型',
  embedding: '向量模型',
  other: '其他模型',
}

const MODEL_KIND_PATTERNS: Array<[ModelKind, string[]]> = [
  [
    'audio',
    [
      'tts',
      'whisper',
      'transcribe',
      'transcription',
      'speech',
      'audio',
      'realtime',
      'voice',
      'asr',
      'sensevoice',
      'cosyvoice',
      'fish-speech',
      'elevenlabs',
    ],
  ],
  [
    'video',
    [
      'sora',
      'veo',
      'kling',
      'hailuo',
      'runway',
      'pika',
      'seedance',
      'cogvideo',
      'vidu',
      'luma',
      't2v',
      'i2v',
      'video',
    ],
  ],
  [
    'image',
    [
      'image',
      'imagen',
      'imagine',
      'dall-e',
      'flux',
      'seedream',
      'cogview',
      'stable-diffusion',
      'sdxl',
      'wanx',
      'kolors',
      'hidream',
      'banana',
      'sensenova-u1',
      'hy-image',
      'h3-image',
      'z-image',
      'midjourney',
    ],
  ],
  ['embedding', ['embed', 'rerank', 'bge-', 'm3e', 'jina-clip']],
  ['other', ['moderation', 'guard', 'safety']],
]

export function modelKindFor(rawId: string): ModelKind {
  const normalized = normalizeModelId(rawId)
  const catalog = lookupModelsDev(rawId) ?? lookupModelsDev(normalized)
  if (catalog?.kind) return catalog.kind
  const id = normalized
  for (const [kind, markers] of MODEL_KIND_PATTERNS) {
    if (markers.some((marker) => id.includes(marker))) return kind
  }
  return 'text'
}

export interface ModelKindSection<T> {
  kind: ModelKind
  label: string
  count: number
  groups: Array<[string, T[]]>
}

const MODEL_VERSION_RE = /(\d+(?:\.\d+)*)/
const MODEL_NAME_COLLATOR = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })

function modelVersion(rawId: string): number[] | null {
  const match = MODEL_VERSION_RE.exec(normalizeModelId(rawId))
  if (!match?.[1]) return null
  return match[1].split('.').map(Number)
}

/** 模型排序：版本号从新到旧，同版本按名称自然顺序。 */
export function compareModelIds(a: string, b: string): number {
  const versionA = modelVersion(a)
  const versionB = modelVersion(b)
  if (versionA && versionB) {
    const length = Math.max(versionA.length, versionB.length)
    for (let index = 0; index < length; index += 1) {
      const diff = (versionB[index] ?? 0) - (versionA[index] ?? 0)
      if (diff !== 0) return diff
    }
  } else if (versionA || versionB) {
    return versionA ? -1 : 1
  }
  return MODEL_NAME_COLLATOR.compare(a, b)
}

export function sortModelIds(ids: string[]): string[] {
  return [...ids].sort(compareModelIds)
}

export function groupModelsByKindAndMaker<T extends { id: string }>(
  models: T[],
): Array<ModelKindSection<T>> {
  const sections = new Map<ModelKind, Map<string, T[]>>()
  for (const model of models) {
    const kind = modelKindFor(model.id)
    const group = modelGroupFor(model.id)
    let families = sections.get(kind)
    if (!families) {
      families = new Map<string, T[]>()
      sections.set(kind, families)
    }
    const list = families.get(group)
    if (list) list.push(model)
    else families.set(group, [model])
  }
  return MODEL_KIND_ORDER.flatMap((kind) => {
    const families = sections.get(kind)
    if (!families) return []
    const groups = [...families.entries()]
      .sort((a, b) => groupRank(a[0]) - groupRank(b[0]) || a[0].localeCompare(b[0]))
      .map(
        ([group, items]) =>
          [group, [...items].sort((a, b) => compareModelIds(a.id, b.id))] as [string, T[]],
      )
    const count = groups.reduce((total, [, items]) => total + items.length, 0)
    return [{ kind, label: MODEL_KIND_LABELS[kind], count, groups }]
  })
}
