// Bundled vendor logos used by the plugin market, installed plugins and
// plugin providers. The picture files under frontend/public/plugin-icons are
// Magpie's bundled icon set (MIT License); the registry.json 'icon' field
// names one of these files, or gives an https/data URL.
import type { PluginProviderInfo } from '@/api/client'

export const PLUGIN_ICON_FILES: Record<string, 'svg' | 'png'> = {
  'ai21': 'svg',
  'ai302-color': 'svg',
  'ai360-color': 'svg',
  'aiand': 'svg',
  'aigocode': 'png',
  'aihubmix-color': 'svg',
  'aionui': 'svg',
  'air': 'svg',
  'alibaba-color': 'svg',
  'alibabacloud-color': 'svg',
  'alma': 'png',
  'amp-color': 'svg',
  'anthropic': 'svg',
  'antigravity-color': 'svg',
  'anyscale-color': 'svg',
  'app-alma': 'png',
  'app-cc-switch': 'png',
  'apple-touch-icon': 'png',
  'aside': 'svg',
  'astrbot': 'svg',
  'atomcode': 'png',
  'avibe': 'png',
  'aws': 'svg',
  'azure-color': 'svg',
  'azureai-color': 'svg',
  'baichuan-color': 'svg',
  'baidu-color': 'svg',
  'baiducloud-color': 'svg',
  'bailian-color': 'svg',
  'baseten': 'svg',
  'bedrock-color': 'svg',
  'bob-color': 'svg',
  'bub': 'svg',
  'burncloud-color': 'svg',
  'bytedance-color': 'svg',
  'catpaw': 'png',
  'cc-haha': 'svg',
  'cerebras': 'svg',
  'chatglm-color': 'svg',
  'cherryin-color': 'svg',
  'cherrystudio-color': 'svg',
  'chutes': 'svg',
  'cindy': 'png',
  'claude-color': 'svg',
  'claudecode-color': 'svg',
  'cline': 'svg',
  'cloudflare-color': 'svg',
  'codebuddy-color': 'svg',
  'codex-color': 'svg',
  'cohere-color': 'svg',
  'cometapi-color': 'svg',
  'commandcode': 'svg',
  'copilot-app': 'png',
  'copilot-color': 'svg',
  'coze': 'svg',
  'craft-agents-color': 'svg',
  'crush': 'png',
  'curl': 'svg',
  'cursor': 'svg',
  'deepinfra-color': 'svg',
  'deepmind-color': 'svg',
  'deepseek-color': 'svg',
  'deeptutor-color': 'svg',
  'delta': 'svg',
  'deveco-color': 'svg',
  'devin': 'svg',
  'dim-color': 'svg',
  'doubao-color': 'svg',
  'empryo-color': 'svg',
  'factory': 'svg',
  'favicon': 'svg',
  'featherless-color': 'svg',
  'feynman': 'svg',
  'fireworks-color': 'svg',
  'flowdown-color': 'svg',
  'friendli': 'svg',
  'fx': 'svg',
  'gemini-color': 'svg',
  'geminicli-color': 'svg',
  'gemma-color': 'svg',
  'giteeai': 'svg',
  'github': 'svg',
  'githubcopilot': 'svg',
  'glama': 'svg',
  'gmicloud': 'svg',
  'google-color': 'svg',
  'googlecloud-color': 'svg',
  'goose': 'svg',
  'gpustack': 'png',
  'grok': 'svg',
  'groq': 'svg',
  'hanako': 'png',
  'hermes': 'svg',
  'hindsight': 'png',
  'huawei-color': 'svg',
  'huaweicloud-color': 'svg',
  'huggingface-color': 'svg',
  'hunyuan-color': 'svg',
  'hyperbolic-color': 'svg',
  'icon-512': 'png',
  'iflytekcloud-color': 'svg',
  'inference': 'svg',
  'infinigence-color': 'svg',
  'infinitary-color': 'svg',
  'internlm-color': 'svg',
  'jcode': 'svg',
  'jina': 'svg',
  'juggler': 'svg',
  'kettu-color': 'svg',
  'kigi': 'svg',
  'kilo': 'svg',
  'kilocode': 'svg',
  'kimi': 'svg',
  'kimi-code-desktop': 'png',
  'kiro-color': 'svg',
  'kling-color': 'svg',
  'kun': 'png',
  'lambda': 'svg',
  'leptonai-color': 'svg',
  'liquid': 'svg',
  'liveagent-color': 'svg',
  'llamacpp': 'svg',
  'llmapi': 'svg',
  'lmstudio': 'svg',
  'lobehub-color': 'svg',
  'lody': 'png',
  'longcat': 'svg',
  'magnitude': 'svg',
  'magpie': 'svg',
  'memory': 'svg',
  'meta-color': 'svg',
  'metaai-color': 'svg',
  'microsoft-color': 'svg',
  'mimocode': 'svg',
  'minimax-color': 'svg',
  'miniq-color': 'svg',
  'mistermorph-color': 'svg',
  'mistral-color': 'svg',
  'mlx-serve': 'png',
  'modelscope-color': 'svg',
  'monica-color': 'svg',
  'moonshot': 'svg',
  'morph-color': 'svg',
  'mothx': 'png',
  'mu': 'svg',
  'nanobot-color': 'svg',
  'nebius': 'svg',
  'newapi-color': 'svg',
  'nextai-translator': 'svg',
  'nousresearch': 'svg',
  'nova-color': 'svg',
  'novita-color': 'svg',
  'nowledge-mem': 'png',
  'nvidia-color': 'svg',
  'obsidian': 'svg',
  'oi': 'svg',
  'ollama': 'svg',
  'omlx': 'svg',
  'omo': 'svg',
  'omp': 'svg',
  'open-code-review': 'svg',
  'openai': 'svg',
  'openbot': 'png',
  'openchamber': 'svg',
  'openclaw': 'svg',
  'opencode': 'svg',
  'openmausbot-color': 'svg',
  'openrouter': 'svg',
  'openwebui': 'svg',
  'orca': 'png',
  'packyapi': 'svg',
  'paimon': 'svg',
  'parasail': 'svg',
  'paseo': 'svg',
  'penguin-color': 'svg',
  'perplexity-color': 'svg',
  'phala-color': 'svg',
  'pi': 'svg',
  'pi-desktop': 'png',
  'pi-roam-color': 'svg',
  'pipellm-color': 'svg',
  'poe': 'svg',
  'popagent': 'png',
  'ppio-color': 'svg',
  'prime-agent': 'svg',
  'proval-color': 'svg',
  'qiniu-color': 'svg',
  'qoder': 'svg',
  'qwen-color': 'svg',
  'qwenpaw': 'svg',
  'raycast': 'svg',
  'reasonix-color': 'svg',
  'reka': 'svg',
  'replicate': 'svg',
  'roocode': 'svg',
  'rtk': 'png',
  'sambanova-color': 'svg',
  'sensenova-color': 'svg',
  'shelley-color': 'svg',
  'siliconcloud-color': 'svg',
  'snow': 'png',
  'snowflake-color': 'svg',
  'sophnet-color': 'svg',
  'spark-color': 'svg',
  'stepfun': 'svg',
  'stepfun-color': 'svg',
  'straico-color': 'svg',
  'strata': 'svg',
  'submodel-color': 'svg',
  'synthetic': 'svg',
  't3code': 'svg',
  'targon-color': 'svg',
  'teleai-color': 'svg',
  'tencent-color': 'svg',
  'tencentcloud-color': 'svg',
  'tiangong-color': 'svg',
  'tinycast': 'svg',
  'together-color': 'svg',
  'trae': 'svg',
  'tuanjie-cowork-color': 'svg',
  'typesafe': 'png',
  'upstage-color': 'svg',
  'venice-color': 'svg',
  'vercel': 'svg',
  'vertexai-color': 'svg',
  'vllm-color': 'svg',
  'volcengine-color': 'svg',
  'voyage-color': 'svg',
  'vscode': 'svg',
  'wenxin-color': 'svg',
  'windsurf': 'svg',
  'workbuddy-color': 'svg',
  'workersai-color': 'svg',
  'wox': 'svg',
  'xai': 'svg',
  'xiaomimimo': 'svg',
  'xinference-color': 'svg',
  'yi': 'svg',
  'yuanbao-color': 'svg',
  'yylx': 'svg',
  'zai': 'svg',
  'zcode': 'png',
  'zed': 'svg',
  'zenmux': 'svg',
  'zeroone': 'svg',
  'zhipu-color': 'svg',
  'zoo-code': 'png',
}

export interface ResolvedPluginIcon {
  src: string
  /** 'bundled' | 'remote' | 'data' */
  kind: 'bundled' | 'remote' | 'data'
}

/** Resolves a registry icon value to a picture URL. */
export function resolvePluginIcon(icon: string | null | undefined): ResolvedPluginIcon | null {
  const raw = (icon ?? '').trim()
  if (!raw) return null
  if (raw.startsWith('data:image/')) return { src: raw, kind: 'data' }
  if (/^https?:\/\//i.test(raw)) return { src: raw, kind: 'remote' }
  const extension = PLUGIN_ICON_FILES[raw]
  if (!extension) return null
  return { src: `/plugin-icons/${raw}.${extension}`, kind: 'bundled' }
}

/** Whether the value is a picture of its own (URL or data URI) instead of a bundled icon name. */
export function isPicturePluginIcon(icon: string | null | undefined): boolean {
  return /^(https?:\/\/|data:image\/)/i.test((icon ?? '').trim())
}

/** Whether the spec points at a local folder instead of an npm package. */
export function isLocalPluginSpec(spec: string): boolean {
  const trimmed = spec.trim()
  return (
    /^[a-zA-Z]:[\\/]/.test(trimmed) ||
    trimmed.startsWith('\\\\') ||
    trimmed.startsWith('/') ||
    trimmed.startsWith('./') ||
    trimmed.startsWith('../') ||
    trimmed.includes('\\') ||
    trimmed.includes('/node_modules/') ||
    trimmed.includes('\\node_modules\\')
  )
}

/** `@magpie-community/opencode-zcode-auth@0.1.93` → `@magpie-community/opencode-zcode-auth`. */
export function pluginSpecPackage(spec: string): string {
  const trimmed = spec.trim()
  if (isLocalPluginSpec(trimmed)) {
    const normalized = trimmed.replace(/\\/g, '/')
    const marker = '/node_modules/'
    const markerAt = normalized.lastIndexOf(marker)
    const tail = markerAt >= 0 ? normalized.slice(markerAt + marker.length) : normalized
    const parts = tail.split('/').filter((part) => part && part !== '.')
    const [scope, name] = parts
    if (scope && name && scope.startsWith('@')) return `${scope}/${name}`
    return parts[parts.length - 1] ?? trimmed
  }
  if (trimmed.startsWith('@')) {
    const versionAt = trimmed.indexOf('@', 1)
    return versionAt > 0 ? trimmed.slice(0, versionAt) : trimmed
  }
  const versionAt = trimmed.indexOf('@')
  return versionAt > 0 ? trimmed.slice(0, versionAt) : trimmed
}

/** Bundled logos for AgentX's built-in subscription provider adapters. */
const BUILTIN_PROVIDER_ICONS: Record<string, string> = {
  '@magpie-community/opencode-workbuddy-auth': 'workbuddy-color',
  '@magpie-community/opencode-qoder-auth': 'qoder',
  '@magpie-community/opencode-codearts-auth': 'huawei-color',
  '@magpie-community/opencode-sensenova-auth': 'sensenova-color',
}

/**
 * The picture for a plugin provider: what its plugin gives it (URL, data URI
 * or bundled icon name), else the icon the market lists for the same package,
 * else the bundled logo for AgentX's built-in subscription adapters.
 */
export function providerIconValue(
  provider: Pick<PluginProviderInfo, 'icon' | 'spec'>,
  marketIcons: Record<string, string>,
): string | null {
  const own = provider.icon.trim()
  if (own && resolvePluginIcon(own)) return own
  const pkg = pluginSpecPackage(provider.spec)
  const market = marketIcons[pkg]
  if (market) return market
  const builtin = BUILTIN_PROVIDER_ICONS[pkg]
  if (builtin) return builtin
  return own || null
}

let marketIconsPromise: Promise<Record<string, string>> | null = null

/** Loads `package → icon` from the plugin market once, shared by all provider cards. */
export function loadMarketPluginIcons(): Promise<Record<string, string>> {
  if (!marketIconsPromise) {
    marketIconsPromise = import('@/api/client')
      .then(({ fetchPlugins }) => fetchPlugins())
      .then((payload) => {
        const map: Record<string, string> = {}
        for (const item of payload.market.items) {
          if (item.icon) map[item.package] = item.icon
        }
        return map
      })
      .catch((err: unknown) => {
        marketIconsPromise = null
        throw err
      })
  }
  return marketIconsPromise
}