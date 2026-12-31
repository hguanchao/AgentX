import type {
  ModelSettings,
  PluginProviderModel,
  PluginProviderModelSettings,
} from '@/api/client'
import type { Protocol } from '@/types'
import { lookupModelsDev } from '@/utils/modelsDev'

/** Editable string form of a model's settings, shared by the provider dialogs. */
export interface ModelSettingsDraft {
  protocol: Protocol | ''
  contextWindow: string
  maxOutput: string
  priceInput: string
  priceOutput: string
  inputTypes: string[]
  capabilities: string[]
  reasoningEfforts: string[]
}

export type ModelSettingsMultiField = 'inputTypes' | 'capabilities' | 'reasoningEfforts'
export type ModelSettingsNumberField =
  | 'contextWindow'
  | 'maxOutput'
  | 'priceInput'
  | 'priceOutput'

export type ModelSettingsBuildResult =
  | { ok: true; value: ModelSettings }
  | { ok: false; error: string }

export const MODEL_INPUT_TYPES: Array<[string, string]> = [
  ['text', '文本'],
  ['image', '图片'],
  ['audio', '音频'],
  ['video', '视频'],
  ['pdf', 'PDF'],
]

export const MODEL_CAPABILITIES: Array<[string, string]> = [
  ['tools', '工具调用'],
  ['structured_output', '结构化输出'],
  ['reasoning', '推理'],
  ['prompt_cache', '提示缓存'],
  ['web_search', '联网搜索'],
]

export const MODEL_REASONING_EFFORTS: Array<[string, string]> = [
  ['off', '关闭'],
  ['low', '低'],
  ['medium', '中'],
  ['high', '高'],
  ['max', '最高'],
]

const MODEL_REASONING_VALUES = MODEL_REASONING_EFFORTS.map(([value]) => value)

function normalizeModelProtocol(value?: string | null): Protocol | '' {
  return value === 'openai' || value === 'responses' || value === 'anthropic' || value === 'gemini'
    ? value
    : ''
}

export function emptyModelSettingsDraft(): ModelSettingsDraft {
  return {
    protocol: '',
    contextWindow: '',
    maxOutput: '',
    priceInput: '',
    priceOutput: '',
    inputTypes: ['text'],
    capabilities: [],
    reasoningEfforts: [],
  }
}

function inferredModelDefaults(
  modelId: string,
): Pick<ModelSettingsDraft, 'inputTypes' | 'capabilities' | 'reasoningEfforts'> {
  const catalog = lookupModelsDev(modelId)
  if (
    catalog?.inputTypes?.length ||
    catalog?.capabilities?.length ||
    catalog?.reasoningEfforts?.length
  ) {
    return {
      inputTypes: catalog?.inputTypes?.length ? [...catalog.inputTypes] : ['text'],
      capabilities: catalog?.capabilities?.length ? [...catalog.capabilities] : [],
      reasoningEfforts: catalog?.reasoningEfforts?.length ? [...catalog.reasoningEfforts] : [],
    }
  }
  const id = modelId.toLowerCase()
  const reasoning =
    /(deepseek-v4|deepseek-r|gpt-5|gpt-6|(^|[^a-z0-9])o[134]([^0-9]|$)|claude-(3[.-]?7|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|kimi-k[23]|glm-5|grok-4|qwen3|qwq|minimax-m|step-[3-5])/.test(
      id,
    )
  const vision =
    /(deepseek-v4|gpt-4o|gpt-4\.1|gpt-5|gpt-6|claude-(3|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|glm-4\.?6v|glm-5|qwen[34].*vl|qwen[34]|kimi.*vl|kimi-k3|grok.*vision)/.test(
      id,
    )
  return {
    inputTypes: vision ? ['text', 'image'] : ['text'],
    capabilities: reasoning ? ['tools', 'reasoning'] : ['tools'],
    reasoningEfforts: reasoning ? ['low', 'medium', 'high', 'max'] : [],
  }
}

/** Draft seeded from the bundled models.dev catalog and local heuristics. */
export function defaultModelSettingsDraft(modelId: string): ModelSettingsDraft {
  const catalog = lookupModelsDev(modelId)
  return {
    ...emptyModelSettingsDraft(),
    ...inferredModelDefaults(modelId),
    contextWindow: catalog?.context ? String(catalog.context) : '',
    maxOutput: catalog?.maxOutput ? String(catalog.maxOutput) : '',
    priceInput: catalog?.priceInput != null ? String(catalog.priceInput) : '',
    priceOutput: catalog?.priceOutput != null ? String(catalog.priceOutput) : '',
  }
}

/** Draft initialized from saved settings, falling back to catalog defaults per field. */
export function draftFromModelSettings(
  settings: ModelSettings | PluginProviderModelSettings | undefined,
  modelId: string,
): ModelSettingsDraft {
  const defaults = defaultModelSettingsDraft(modelId)
  if (!settings) return defaults
  return {
    protocol: normalizeModelProtocol(settings.protocol),
    contextWindow: settings.contextWindow != null ? String(settings.contextWindow) : '',
    maxOutput: settings.maxOutput != null ? String(settings.maxOutput) : '',
    priceInput: settings.priceInput != null ? String(settings.priceInput) : '',
    priceOutput: settings.priceOutput != null ? String(settings.priceOutput) : '',
    inputTypes: settings.inputTypes?.length ? [...settings.inputTypes] : defaults.inputTypes,
    capabilities: settings.capabilities?.length ? [...settings.capabilities] : defaults.capabilities,
    reasoningEfforts: settings.reasoningEfforts?.length
      ? [...settings.reasoningEfforts]
      : defaults.reasoningEfforts,
  }
}

/** Draft for a provider-hosted (subscription plugin) model, using host metadata as fallback. */
export function draftFromPluginModel(
  model: PluginProviderModel,
  settings?: PluginProviderModelSettings,
): ModelSettingsDraft {
  const catalog = lookupModelsDev(model.id)
  const contextWindow =
    settings?.contextWindow ?? (model.context > 0 ? model.context : (catalog?.context ?? null))
  const maxOutput =
    settings?.maxOutput ?? (model.output > 0 ? model.output : (catalog?.maxOutput ?? null))
  const inputTypes =
    settings?.inputTypes ??
    (model.inputs.length > 0
      ? model.inputs
      : catalog?.inputTypes?.length
        ? catalog.inputTypes
        : model.image
          ? ['text', 'image']
          : ['text'])
  const capabilities =
    settings?.capabilities ??
    (catalog?.capabilities?.length
      ? catalog.capabilities
      : model.reasoning
        ? ['tools', 'reasoning']
        : ['tools'])
  const variants = model.variants
    .map((variant) => (variant === 'none' ? 'off' : variant))
    .filter((variant) => MODEL_REASONING_VALUES.includes(variant))
  const reasoningEfforts =
    settings?.reasoningEfforts ?? (variants.length > 0 ? variants : (catalog?.reasoningEfforts ?? []))
  return {
    protocol: normalizeModelProtocol(settings?.protocol),
    contextWindow: contextWindow != null ? String(contextWindow) : '',
    maxOutput: maxOutput != null ? String(maxOutput) : '',
    priceInput:
      settings?.priceInput != null
        ? String(settings.priceInput)
        : catalog?.priceInput != null
          ? String(catalog.priceInput)
          : '',
    priceOutput:
      settings?.priceOutput != null
        ? String(settings.priceOutput)
        : catalog?.priceOutput != null
          ? String(catalog.priceOutput)
          : '',
    inputTypes: [...inputTypes],
    capabilities: [...capabilities],
    reasoningEfforts: [...reasoningEfforts],
  }
}

/** Whether the draft carries any non-default override worth persisting. */
export function hasMeaningfulModelSettings(draft: ModelSettingsDraft): boolean {
  const hasNumbers = [
    draft.contextWindow,
    draft.maxOutput,
    draft.priceInput,
    draft.priceOutput,
  ].some((value) => value.trim() !== '')
  const defaultInputs = draft.inputTypes.length === 1 && draft.inputTypes[0] === 'text'
  return (
    hasNumbers ||
    draft.protocol !== '' ||
    draft.capabilities.length > 0 ||
    draft.reasoningEfforts.length > 0 ||
    !defaultInputs
  )
}

function parseOptionalNumber(raw: string): number | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  const value = Number(trimmed)
  return Number.isFinite(value) ? value : null
}

function validatePositive(
  modelId: string,
  label: string,
  raw: string,
): number | null | string {
  const trimmed = raw.trim()
  if (!trimmed) return null
  if (!/^[1-9]\d*$/.test(trimmed) || !Number.isFinite(Number(trimmed))) {
    return `模型「${modelId}」${label}需为正整数`
  }
  return Number(trimmed)
}

function validatePrice(modelId: string, label: string, raw: string): number | null | string {
  const trimmed = raw.trim()
  if (!trimmed) return null
  if (!/^\d+(\.\d+)?$/.test(trimmed) || !Number.isFinite(Number(trimmed))) {
    return `模型「${modelId}」${label}格式无效`
  }
  return Number(trimmed)
}

/** Validates the draft and converts it into the API payload. */
export function buildModelSettings(
  modelId: string,
  draft: ModelSettingsDraft,
): ModelSettingsBuildResult {
  const contextWindow = validatePositive(modelId, '上下文窗口', draft.contextWindow)
  if (typeof contextWindow === 'string') return { ok: false, error: contextWindow }
  const maxOutput = validatePositive(modelId, '最大输出', draft.maxOutput)
  if (typeof maxOutput === 'string') return { ok: false, error: maxOutput }
  const priceInput = validatePrice(modelId, '输入价格', draft.priceInput)
  if (typeof priceInput === 'string') return { ok: false, error: priceInput }
  const priceOutput = validatePrice(modelId, '输出价格', draft.priceOutput)
  if (typeof priceOutput === 'string') return { ok: false, error: priceOutput }
  return {
    ok: true,
    value: {
      protocol: draft.protocol === '' ? null : draft.protocol,
      contextWindow,
      maxOutput,
      priceInput,
      priceOutput,
      inputTypes: [...draft.inputTypes],
      capabilities: [...draft.capabilities],
      reasoningEfforts: [...draft.reasoningEfforts],
    },
  }
}

/** Unvalidated conversion used when drafts were already validated on save. */
export function toModelSettings(draft: ModelSettingsDraft): ModelSettings {
  const contextWindow = parseOptionalNumber(draft.contextWindow)
  const maxOutput = parseOptionalNumber(draft.maxOutput)
  return {
    protocol: draft.protocol === '' ? null : draft.protocol,
    contextWindow: contextWindow === null ? null : Math.trunc(contextWindow),
    maxOutput: maxOutput === null ? null : Math.trunc(maxOutput),
    priceInput: parseOptionalNumber(draft.priceInput),
    priceOutput: parseOptionalNumber(draft.priceOutput),
    inputTypes: [...draft.inputTypes],
    capabilities: [...draft.capabilities],
    reasoningEfforts: [...draft.reasoningEfforts],
  }
}

export function formatContextLabel(raw: string | undefined): string {
  const value = Number(raw)
  if (!raw || !Number.isFinite(value) || value <= 0) return ''
  if (value >= 1_000_000) return `${Number((value / 1_000_000).toFixed(1))}M`
  if (value >= 1_000) return `${Math.round(value / 1_000)}K`
  return String(Math.round(value))
}
