// Muse（muse.ai）内置订阅供应商：参考 muse2api（E:\Projects\muse2api）与
// magpie-muse-web 的网页引擎实现，在 AgentX 内直接完成浏览器登录、多账号调度、
// 用量查询、对话以及生图/生视频，不需要另行运行 muse2api 服务。
import { spawn } from "node:child_process"
import { existsSync, readFileSync } from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { buildEngineEnv, resolveProxy } from "./engine/net.mjs"

const PROVIDER = "muse"
const ENGINE = "agentx-muse"
const ENGINE_VERSION = "0.8.3-agentx.1"
const ENGINE_PORT = 18612
const CONTROL_TIMEOUT_MS = 15_000
const ENGINE_START_MS = 20_000
const LOGIN_LIMIT_MS = 20 * 60_000
const MAX_POLL_MISSES = 20
const REFRESH_LEAD_MS = 10 * 60_000
const HERE = path.dirname(fileURLToPath(import.meta.url))
const ENGINE_MAIN = path.join(HERE, "engine", "main.mjs")
const ENGINE_HOME = process.env.MUSE_WEB_HOME || path.resolve(HERE, "..", "..", "muse-engine")

const MODELS = {
  "muse-spark": {
    name: "Muse Spark",
    reasoning: false,
    attachment: false,
    tool_call: true,
    modalities: { input: ["text"], output: ["text"] },
    limit: { context: 128000, output: 16000 },
    cost: { input: 0, output: 0, cache_read: 0, cache_write: 0 },
  },
  "muse-image": {
    name: "Muse Image",
    reasoning: false,
    attachment: true,
    tool_call: false,
    modalities: { input: ["text", "image"], output: ["image"] },
    limit: { context: 32000, output: 8192 },
    cost: { input: 0, output: 0, cache_read: 0, cache_write: 0 },
  },
  "muse-video": {
    name: "Muse Video",
    reasoning: false,
    attachment: true,
    tool_call: false,
    modalities: { input: ["text", "image"], output: ["video"] },
    limit: { context: 32000, output: 8192 },
    cost: { input: 0, output: 0, cache_read: 0, cache_write: 0 },
  },
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

function current(version) {
  if (!version) return false
  const a = String(version).split(".").map((part) => parseInt(part, 10) || 0)
  const b = String(ENGINE_VERSION).split(".").map((part) => parseInt(part, 10) || 0)
  for (let i = 0; i < 3; i++) if ((a[i] || 0) !== (b[i] || 0)) return (a[i] || 0) > (b[i] || 0)
  return true
}

async function readJson(res) {
  try {
    return await res.json()
  } catch {
    return null
  }
}

function origin() {
  return `http://127.0.0.1:${ENGINE_PORT}`
}

function engineBaseURL() {
  return `${origin()}/v1`
}

function engineKey() {
  const file = path.join(ENGINE_HOME, "engine.key")
  return existsSync(file) ? readFileSync(file, "utf8").trim() : ""
}

function engineHeaders(key, handle) {
  const headers = { connection: "close" }
  if (handle) headers["x-muse-account"] = handle
  if (key) headers.authorization = `Bearer ${key}`
  return headers
}

function handleOf(auth) {
  const value = auth?.type === "api" ? auth.key : auth?.type === "oauth" ? auth.refresh || auth.access : ""
  return typeof value === "string" ? value.trim() : ""
}

function structured(windows) {
  if (!Array.isArray(windows)) return []
  return windows.filter(
    (item) =>
      item &&
      typeof item.name === "string" &&
      item.name.trim() !== "" &&
      typeof item.used === "number" &&
      item.used >= 0 &&
      item.used <= 100,
  )
}

let starting = null
let startingForced = false
let checkedAt = 0

async function running() {
  try {
    const res = await fetch(`${origin()}/v1/health`, { signal: AbortSignal.timeout(1500) })
    const body = res.ok ? await readJson(res) : null
    return body?.engine === ENGINE ? String(body.version || "?") : ""
  } catch {
    return ""
  }
}

async function retire() {
  await fetch(`${origin()}/v1/shutdown`, {
    method: "POST",
    headers: engineHeaders(engineKey(), ""),
    signal: AbortSignal.timeout(CONTROL_TIMEOUT_MS),
  }).catch(() => {})
  const end = Date.now() + 8000
  while (Date.now() < end && (await running())) await sleep(250)
}

function ensureEngine({ force = false } = {}) {
  if (!force && Date.now() - checkedAt < 30_000) return Promise.resolve(true)
  if (starting) {
    if (force && !startingForced) {
      return starting.then((ok) => (ok ? ok : ensureEngine({ force: true })))
    }
    return starting
  }
  startingForced = force
  starting = (async () => {
    const version = await running()
    if (current(version)) return true
    if (version) await retire()
    const proxy = resolveProxy(process.env)
    const baseEnv = { ...process.env, MUSE_WEB_HOME: ENGINE_HOME }
    if (proxy !== "direct") {
      if (!baseEnv.HTTPS_PROXY && !baseEnv.https_proxy) baseEnv.HTTPS_PROXY = proxy
      if (!baseEnv.HTTP_PROXY && !baseEnv.http_proxy) baseEnv.HTTP_PROXY = proxy
    }
    const env = buildEngineEnv(baseEnv, { visible: false, parentPid: process.pid })
    const child = spawn(process.execPath, [ENGINE_MAIN], {
      detached: true,
      stdio: "ignore",
      windowsHide: true,
      env,
    })
    child.on("error", () => {})
    child.unref()
    const end = Date.now() + ENGINE_START_MS
    while (Date.now() < end) {
      await sleep(300)
      if (current(await running())) return true
    }
    return false
  })()
    .then((ok) => {
      if (ok) checkedAt = Date.now()
      return ok
    })
    .finally(() => {
      starting = null
      startingForced = false
    })
  return starting
}

async function control(pathname, method, handle, payload, timeoutMs = CONTROL_TIMEOUT_MS) {
  if (!(await ensureEngine())) return null
  const headers = engineHeaders(engineKey(), handle)
  if (payload !== undefined) headers["content-type"] = "application/json"
  try {
    return await fetch(`${origin()}${pathname}`, {
      method,
      headers,
      ...(payload !== undefined ? { body: JSON.stringify(payload) } : {}),
      signal: AbortSignal.timeout(timeoutMs),
    })
  } catch {
    checkedAt = 0
    return null
  }
}

async function browserLogin() {
  const res = await control("/v1/login", "POST", "")
  if (!res?.ok) {
    if (!res) throw new Error("Muse 引擎没有启动，请稍后重试或重启 AgentX")
    const errBody = await readJson(res)
    const detail =
      typeof errBody?.error?.message === "string" && errBody.error.message.trim()
        ? `：${errBody.error.message.trim()}`
        : ""
    throw new Error(`Muse 引擎没能开始登录（HTTP ${res.status}）${detail}`)
  }
  const started = await readJson(res)
  if (!started?.id) throw new Error("Muse 引擎返回的登录信息不完整")
  const loginUrl = typeof started.url === "string" && started.url.trim() ? started.url.trim() : ""
  if (!loginUrl) throw new Error("Muse 引擎返回的授权链接不完整")
  let cancelled = false
  return {
    url: loginUrl,
    method: "auto",
    async callback() {
      const end = Date.now() + LOGIN_LIMIT_MS
      let misses = 0
      while (!cancelled && Date.now() < end) {
        await sleep(1500)
        if (cancelled) return { type: "failed", error: "登录已取消" }
        const poll = await control(`/v1/login/${started.id}`, "GET", "")
        if (!poll) {
          misses++
          if (misses >= MAX_POLL_MISSES) return { type: "failed", error: "Muse 引擎连续不可达，无法继续查询登录状态" }
          continue
        }
        misses = 0
        if (!poll.ok) return { type: "failed", error: `Muse 登录状态读取失败（HTTP ${poll.status}）` }
        const state = await readJson(poll)
        if (!state || typeof state !== "object") return { type: "failed", error: "Muse 登录状态格式无效" }
        if (state.status === "done") {
          const handle = typeof state.handle === "string" ? state.handle.trim() : ""
          if (!handle) return { type: "failed", error: "muse.ai 登录：引擎没有返回账号句柄" }
          const expires = Number.isFinite(state.expires) ? state.expires : Date.now() + 86_400_000
          const label = typeof state.label === "string" ? state.label.trim() : ""
          return {
            type: "success",
            refresh: handle,
            access: handle,
            expires,
            ...(label ? { accountId: label } : {}),
            ...(label.includes("@") ? { email: label } : {}),
          }
        }
        if (state.status === "failed") return { type: "failed", error: `muse.ai 登录：${state.error || "没有完成"}` }
      }
      return { type: "failed", error: cancelled ? "登录已取消" : "muse.ai 登录：没有在时限内完成" }
    },
    async cancel() {
      cancelled = true
      await control(`/v1/login/${started.id}/cancel`, "POST", "", {}).catch(() => {})
    },
  }
}

function isOurs(input) {
  const id = input?.model?.providerID || input?.provider?.info?.id || input?.message?.model?.providerID || ""
  return id === PROVIDER || id === "muse-plugin"
}

export const MusePlugin = async () => ({
  config: async (cfg) => {
    cfg.provider ??= {}
    const was = cfg.provider[PROVIDER] ?? {}
    cfg.provider[PROVIDER] = {
      ...was,
      name: was.name ?? "Muse",
      npm: was.npm ?? "@ai-sdk/openai-compatible",
      api: was.api ?? engineBaseURL(),
      models: { ...MODELS, ...(was.models ?? {}) },
    }
  },

  auth: {
    provider: PROVIDER,
    maxConcurrency: 1,
    refreshLead: REFRESH_LEAD_MS,
    methods: [
      {
        type: "oauth",
        label: "muse.ai 网页账号",
        authorize: () => browserLogin(),
      },
    ],
    async refresh(auth) {
      const handle = handleOf(auth)
      if (!handle) throw Object.assign(new Error("Muse 账号凭据缺失，请重新登录"), { signIn: "expired" })
      const res = await control("/v1/session/refresh", "POST", handle)
      if (!res) throw new Error("Muse 引擎不可达")
      if (res.status === 401) {
        const body = await readJson(res)
        if (body?.error?.code === "engine_key_invalid") {
          throw new Error(body?.error?.message || "Muse 引擎密钥无效")
        }
        throw Object.assign(new Error("muse.ai 会话已失效，请重新登录"), { signIn: "expired" })
      }
      if (!res.ok) throw new Error("muse.ai 会话刷新失败")
      const body = (await readJson(res)) || {}
      const expires = Number.isFinite(body.expires)
        ? body.expires
        : Number.isFinite(auth?.expires) && auth.expires > Date.now()
          ? auth.expires
          : Date.now() + 86_400_000
      return auth?.type === "oauth" ? { access: handle, refresh: handle, expires } : { expires }
    },
    async usage(getAuth) {
      const handle = handleOf(await getAuth())
      if (!handle) return { error: "Muse 账号凭据缺失，请重新登录", signIn: "expired" }
      const res = await control("/v1/usage", "GET", handle)
      if (!res) return { error: "Muse 引擎不可达" }
      const body = (await readJson(res)) || {}
      if (res.status === 401) {
        if (body?.error?.code === "engine_key_invalid") return { error: body?.error?.message || "Muse 引擎密钥无效" }
        return { error: "muse.ai 登录已过期，请重新登录", signIn: "expired" }
      }
      if (!res.ok) return { error: body?.error?.message || "用量读取失败" }
      const text = (v) => (typeof v === "string" && v.trim() ? v.trim() : "")
      const card = {
        ...(text(body.plan) ? { plan: text(body.plan) } : {}),
        ...(text(body.user) ? { user: text(body.user) } : {}),
        ...(text(body.until) ? { until: text(body.until) } : {}),
        ...(text(body.asOf) ? { asOf: text(body.asOf) } : {}),
        ...(typeof body.stale === "boolean" ? { stale: body.stale } : {}),
      }
      const windows = structured(body.windows)
      if (windows.length) return { ...card, windows, signIn: "kept" }
      if (body.notRead || card.plan) return { ...card, windows: [], notRead: true, signIn: "kept" }
      return { error: text(body.error) || "用量数据不可用" }
    },
    async loader(getAuth) {
      return {
        baseURL: engineBaseURL(),
        async fetch(input, init) {
          const auth = await getAuth()
          const handle = handleOf(auth)
          if (!handle) throw Object.assign(new Error("Muse 账号凭据缺失，请重新登录"), { signIn: "expired" })
          const isReq = input instanceof Request
          const incoming = new Headers(isReq ? input.headers : undefined)
          if (init?.headers) new Headers(init.headers).forEach((value, name) => incoming.set(name, value))
          const target = isReq ? input.url : input
          const method = init?.method ?? (isReq ? input.method : undefined)
          const body = init?.body !== undefined ? init.body : isReq ? input.body : undefined
          const signal = init?.signal ?? (isReq ? input.signal : undefined)
          const session = incoming.get("x-muse-session") || incoming.get("x-magpie-session")
          const isStreamBody = typeof ReadableStream !== "undefined" && body instanceof ReadableStream
          const send = async () => {
            const ok = await ensureEngine()
            if (!ok) throw new Error("Muse 引擎没有启动")
            const headers = new Headers(engineHeaders(engineKey(), handle))
            for (const name of ["content-type", "accept"]) {
              const value = incoming.get(name)
              if (value) headers.set(name, value)
            }
            if (session) headers.set("x-muse-session", session)
            const reqInit = { method, headers, body, signal }
            if (isStreamBody) reqInit.duplex = "half"
            return fetch(target, reqInit)
          }
          let res
          try {
            res = await send()
          } catch (err) {
            const unretryable = isStreamBody || (isReq && input.bodyUsed)
            if (unretryable || signal?.aborted || !(await ensureEngine({ force: true }))) throw err
            res = await send()
          }
          const out = new Headers(res.headers)
          out.delete("content-length")
          if (res.status === 401) {
            const body = await readJson(res.clone())
            if (body?.error?.code !== "engine_key_invalid") out.set("x-magpie-sign-in", "expired")
          } else if (res.ok) {
            out.set("x-magpie-sign-in", "kept")
          }
          return new Response(res.body, { status: res.status, statusText: res.statusText, headers: out })
        },
      }
    },
  },

  "chat.headers": async (input, output) => {
    if (!isOurs(input)) return
    if (input.sessionID) output.headers["x-muse-session"] = input.sessionID
  },
})
