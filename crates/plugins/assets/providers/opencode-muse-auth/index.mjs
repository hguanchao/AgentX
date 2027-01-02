// Muse（muse.ai）订阅供应商适配器：通过自建 muse2api 网关（E:\Projects\muse2api）
// 把 muse.ai 网页额度接入 AgentX。
//
// - 登录：填写 muse2api 服务地址（默认 http://127.0.0.1:18610）与 MUSE2API_KEY，
//   现场请求 /v1/models 校验连通性与密钥，并确认账号池里已有启用的 muse.ai 账号；
// - 模型：muse-spark（对话）、muse-image（生图 / 图生图）、muse-video（生视频）；
// - 用量：读取 /admin/status，展示账号池状态与各账号缓存的每周额度；
// - 媒体：对话、生图与生视频都经 muse2api 的 /v1/* 转发，生成结果里的相对
//   /v1/media/... 地址会补成 muse2api 的绝对地址。

const PROVIDER_ID = "muse"
const PROVIDER_NAME = "Muse"
const DEFAULT_BASE = "http://127.0.0.1:18610"
const CHAT_MODEL = "muse-spark"
const IMAGE_MODEL = "muse-image"
const VIDEO_MODEL = "muse-video"
const ZERO = { input: 0, output: 0, cache_read: 0, cache_write: 0 }

const MODELS = {
  [CHAT_MODEL]: {
    name: "Muse Spark",
    reasoning: false,
    attachment: false,
    tool_call: true,
    modalities: { input: ["text"], output: ["text"] },
    limit: { context: 128000, output: 16000 },
    cost: ZERO,
  },
  [IMAGE_MODEL]: {
    name: "Muse Image",
    reasoning: false,
    attachment: true,
    tool_call: false,
    modalities: { input: ["text", "image"], output: ["image"] },
    limit: { context: 32000, output: 8192 },
    cost: ZERO,
  },
  [VIDEO_MODEL]: {
    name: "Muse Video",
    reasoning: false,
    attachment: true,
    tool_call: false,
    modalities: { input: ["text", "image"], output: ["video"] },
    limit: { context: 32000, output: 8192 },
    cost: ZERO,
  },
}

function trimBase(value) {
  return String(value ?? "")
    .trim()
    .replace(/\/+$/, "")
    .replace(/\/v1$/i, "")
}

function siteBase(value) {
  return trimBase(value) || DEFAULT_BASE
}

function apiBase(value) {
  return `${siteBase(value)}/v1`
}

function checkBaseUrl(value) {
  const raw = String(value ?? "").trim()
  if (!raw) return undefined
  let url
  try {
    url = new URL(raw)
  } catch {
    return "不是合法 URL"
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return "需要 http:// 或 https:// 开头"
  }
  if (/\/v1\/?$/i.test(url.pathname)) return "地址不要带 /v1（会自动补全）"
  return undefined
}

function normalizeKey(value) {
  return String(value ?? "")
    .trim()
    .replace(/^Bearer\s+/i, "")
}

function authHeaders(key) {
  return { Authorization: `Bearer ${key}`, Accept: "application/json" }
}

function errorText(err) {
  return err?.message ? String(err.message) : String(err)
}

// 登录表单：baseUrl 可留空（回车用默认本机地址），apiKey 必填。
const PROMPTS = [
  {
    type: "text",
    key: "baseUrl",
    message: "muse2api 服务地址（留空使用本机默认地址）",
    placeholder: DEFAULT_BASE,
    required: false,
    validate: checkBaseUrl,
  },
  {
    type: "password",
    key: "apiKey",
    message: "MUSE2API_KEY",
    placeholder: "m2a_…",
    validate: (value) => (normalizeKey(value) ? undefined : "请填写 MUSE2API_KEY"),
  },
]

function askPrompt(inputs) {
  const given = inputs && typeof inputs === "object" ? inputs : {}
  if (!("baseUrl" in given)) {
    return {
      type: "text",
      key: "baseUrl",
      message: PROMPTS[0].message,
      placeholder: DEFAULT_BASE,
      required: false,
    }
  }
  if (!("apiKey" in given)) {
    return {
      type: "password",
      key: "apiKey",
      message: PROMPTS[1].message,
      placeholder: "m2a_…",
    }
  }
  return null
}

// 读取 muse2api 的账号池概览；服务不可达或没有权限时返回 null。
async function poolSummary(root, key, timeout = 8000) {
  try {
    const res = await fetch(`${root}/admin/status`, {
      headers: authHeaders(key),
      signal: AbortSignal.timeout(timeout),
    })
    if (!res.ok) return null
    const body = await res.json()
    const stats = body?.stats && typeof body.stats === "object" ? body.stats : {}
    const accounts = Array.isArray(body?.accounts) ? body.accounts : []
    return {
      total: Number(stats.total) || 0,
      enabled: Number(stats.enabled) || 0,
      healthy: Number(stats.healthy) || 0,
      error: Number(stats.error) || 0,
      browser: body?.browser_running === true,
      accounts,
    }
  } catch {
    return null
  }
}

function poolPlan(pool) {
  if (!pool) return "muse2api"
  return `muse2api · ${pool.enabled} 个账号`
}

// 校验 muse2api 连通性、API Key 与账号池状态。
async function probeGateway(base, key) {
  const root = siteBase(base)
  let res
  try {
    res = await fetch(`${root}/v1/models`, {
      headers: authHeaders(key),
      signal: AbortSignal.timeout(10_000),
    })
  } catch (err) {
    return { ok: false, error: `无法连接 muse2api 服务（${root}）：${errorText(err)}` }
  }
  if (res.status === 401 || res.status === 403) {
    return { ok: false, error: `MUSE2API_KEY 无效（muse2api 返回 HTTP ${res.status}）` }
  }
  if (!res.ok) {
    return {
      ok: false,
      error: `muse2api 返回 HTTP ${res.status}，请确认地址指向可用的 muse2api 服务`,
    }
  }
  const pool = await poolSummary(root, key)
  if (pool && pool.total === 0) {
    return {
      ok: false,
      error: "muse2api 已连接，但账号池为空：请先在 muse2api 管理页导入 muse.ai 账号",
    }
  }
  if (pool && pool.enabled === 0) {
    return {
      ok: false,
      error: "muse2api 账号池里没有启用的账号：请先在 muse2api 管理页启用 muse.ai 账号",
    }
  }
  return { ok: true, root, pool }
}

export const MusePlugin = async () => ({
  config: async (cfg) => {
    cfg.provider ??= {}
    const was = cfg.provider[PROVIDER_ID] ?? {}
    cfg.provider[PROVIDER_ID] = {
      ...was,
      name: was.name ?? PROVIDER_NAME,
      npm: was.npm ?? "@ai-sdk/openai-compatible",
      api: was.api ?? `${DEFAULT_BASE}/v1`,
      models: { ...MODELS, ...(was.models ?? {}) },
    }
  },

  auth: {
    provider: PROVIDER_ID,
    maxConcurrency: 4,
    methods: [
      {
        type: "api",
        label: "muse2api 服务（地址与 MUSE2API_KEY）",
        placeholder: "m2a_…",
        keyless: true,
        prompts: PROMPTS,
        ask: askPrompt,
        async authorize(inputs) {
          const base = siteBase(inputs?.baseUrl)
          const key = normalizeKey(inputs?.apiKey ?? inputs?.key)
          if (!key) return { type: "failed", error: "请填写 MUSE2API_KEY" }
          const probe = await probeGateway(base, key)
          if (!probe.ok) return { type: "failed", error: probe.error }
          return {
            type: "success",
            key,
            metadata: {
              baseUrl: probe.root,
              plan: poolPlan(probe.pool),
              // 账号标题显示连接的是哪个 muse2api 服务
              email: probe.root,
            },
          }
        },
      },
    ],

    async loader(getAuth) {
      const auth = await getAuth()
      const key = normalizeKey(auth?.key)
      if (!key) return {}
      const base = apiBase(auth?.metadata?.baseUrl)
      const origin = new URL(base).origin
      return {
        baseURL: base,
        apiKey: key,
        async fetch(input, init) {
          const res = await fetch(input, init)
          const url = typeof input === "string" ? input : input?.url ?? ""
          if (res.status === 401) {
            const headers = new Headers(res.headers)
            headers.set("x-magpie-sign-in", "expired")
            return new Response(res.body, {
              status: res.status,
              statusText: res.statusText,
              headers,
            })
          }
          if (res.ok && /\/images\/generations(?:\?|$)/.test(url)) {
            // muse2api 未配置 PUBLIC_BASE 时返回相对 /v1/media/... 地址，
            // 补全为 muse2api 的绝对地址，AgentX 与客户端才能直接下载。
            const text = await res.text()
            try {
              const body = JSON.parse(text)
              let changed = false
              if (Array.isArray(body?.data)) {
                for (const item of body.data) {
                  if (item && typeof item.url === "string" && item.url.startsWith("/")) {
                    item.url = `${origin}${item.url}`
                    changed = true
                  }
                }
              }
              if (changed) {
                return new Response(JSON.stringify(body), {
                  status: res.status,
                  statusText: res.statusText,
                  headers: { "content-type": "application/json" },
                })
              }
            } catch {
              // 非 JSON 响应按原文返回
            }
            return new Response(text, {
              status: res.status,
              statusText: res.statusText,
              headers: { "content-type": res.headers.get("content-type") || "application/json" },
            })
          }
          return res
        },
      }
    },

    async usage(getAuth) {
      const auth = await getAuth()
      const key = normalizeKey(auth?.key)
      if (!key) return { error: "muse2api 凭据缺失，请重新登录", signIn: "expired" }
      const root = siteBase(auth?.metadata?.baseUrl)
      let res
      try {
        res = await fetch(`${root}/admin/status`, {
          headers: authHeaders(key),
          signal: AbortSignal.timeout(8000),
        })
      } catch (err) {
        return { error: `无法连接 muse2api 服务：${errorText(err)}` }
      }
      if (res.status === 401 || res.status === 403) {
        return { error: "MUSE2API_KEY 无效，请重新登录", signIn: "expired" }
      }
      if (!res.ok) return { error: `muse2api 返回 HTTP ${res.status}` }
      let body
      try {
        body = await res.json()
      } catch {
        return { error: "muse2api /admin/status 返回非 JSON" }
      }
      const stats = body?.stats && typeof body.stats === "object" ? body.stats : {}
      const accounts = Array.isArray(body?.accounts) ? body.accounts : []
      const enabled = Number(stats.enabled) || 0
      const healthy = Number(stats.healthy) || 0
      const errors = Number(stats.error) || 0
      const browser = body?.browser_running === true
      const windows = [
        {
          name: "账号池",
          display: `${enabled} 个启用 · ${healthy} 个可用${errors > 0 ? ` · ${errors} 个异常` : ""} · ${
            browser ? "浏览器运行中" : "浏览器未启动"
          }`,
        },
      ]
      for (const account of accounts) {
        const quota = account?.quota
        if (!quota || typeof quota !== "object") continue
        const used = Number(quota.weekly_used_pct)
        if (!Number.isFinite(used)) continue
        const label = String(account.label || account.id || "账号").trim()
        const reset = String(quota.weekly_reset || "").trim()
        windows.push({
          name: `${label} · 周额度`,
          used: Math.max(0, used),
          display: reset ? `每周重置：${reset}` : "",
        })
      }
      return {
        plan: `muse2api · ${enabled} 个账号`,
        windows,
        signIn: "kept",
      }
    },
  },
})
