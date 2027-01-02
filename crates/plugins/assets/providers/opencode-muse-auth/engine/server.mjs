// Loopback HTTP surface of the engine. Same contract as the Python engine:
// chat SSE · 401 sign-in expired · 429 account busy · 503 engine trouble.
import http from "node:http"
import { randomUUID, timingSafeEqual } from "node:crypto"
import { browserStatus, isAllowedBrowser } from "./browser.mjs"
import { AuthError, expiryMs, GenerationError, PromptTooLongError, QuotaError, redact, renewSession } from "./muse.mjs"
import { generateMedia } from "./media.mjs"
import { buildImagePrompt, buildVideoPrompt, videoSeconds } from "./prompts-media.mjs"
import { buildPrompt, PromptError } from "./prompt.mjs"
import { functions, parseToolCalls, stripLabels, stripMuseArtifacts, toolChoiceName, TOOLS_REMINDER, toolChoiceRequired, toolsPrompt } from "./tools.mjs"

import { VERSION } from "./version.mjs"

export { VERSION }
const MODEL = "muse-spark"
const USAGE_STALE_MS = 30 * 60_000
const USAGE_AFTER_CHAT_MS = 2 * 60_000
const BACKGROUND_PATHS = new Set(["/v1/health", "/v1/session/refresh"])
const isBackgroundPath = (pathname) => BACKGROUND_PATHS.has(pathname) || pathname.startsWith("/api/login/")

class HttpError extends Error {
  constructor(status, message, code = "", retryAfter = 0) {
    super(message)
    this.status = status
    this.code = code
    this.retryAfter = retryAfter
  }
}

function same(a, b) {
  const x = Buffer.from(String(a))
  const y = Buffer.from(String(b))
  return x.length === y.length && timingSafeEqual(x, y)
}

function json(res, status, body) {
  const data = JSON.stringify(body)
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(data) })
  res.end(data)
}

function fail(res, status, message, { code = "", retryAfter = 0 } = {}) {
  const type = status === 401 ? "authentication_error"
    : status === 429 ? "rate_limit_error"
    : status >= 400 && status < 500 ? "invalid_request_error"
    : "engine_error"
  const data = JSON.stringify({ error: { message: redact(message), type, ...(code ? { code } : {}) } })
  const headers = { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(data) }
  if (retryAfter > 0) headers["retry-after"] = String(Math.max(1, Math.ceil(retryAfter)))
  res.writeHead(status, headers)
  res.end(data)
}

// A GenerationError's message is the only thing the page gave us; turn it into a code the
// gateway and the agent can act on (retry now, wait for the VM, or re-sign-in).
function generationCode(err) {
  const text = String(err?.message || "")
  if (/预热|warming/i.test(text)) return ["vm_warming", 10]
  if (/页面|page|加载/i.test(text)) return ["page_unavailable", 10]
  if (/超时|timeout/i.test(text)) return ["upstream_timeout", 5]
  if (/没有发出去|send/i.test(text)) return ["send_failed", 2]
  return ["engine_unavailable", 5]
}

async function body(req, limit = 8 << 20) {
  const chunks = []
  let size = 0
  for await (const chunk of req) {
    size += chunk.length
    if (size > limit) throw new HttpError(413, "request too large", "request_too_large")
    chunks.push(chunk)
  }
  if (!size) return {}
  let parsed
  try {
    parsed = JSON.parse(Buffer.concat(chunks).toString("utf8"))
  } catch {
    throw new HttpError(400, "invalid JSON body", "invalid_json")
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new HttpError(400, "JSON body must be an object", "invalid_json_object")
  }
  return parsed
}

function loginPage(id) {
  return `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>登录 Muse</title>
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
:root{color-scheme:light dark;font:15px/1.6 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif}
*{box-sizing:border-box}
[hidden]{display:none!important}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:Canvas;color:CanvasText}
main{width:min(34rem,calc(100vw - 2rem));padding:1.75rem;border:1px solid color-mix(in srgb,CanvasText 12%,transparent);border-radius:16px;background:Canvas}
h1{font-size:1.2rem;margin:0;font-weight:650}
.sub{margin:.25rem 0 1.25rem;font-size:.875rem;opacity:.6}
.status{display:flex;align-items:center;gap:.5rem;font-weight:600}
.dot{flex:none;width:.55rem;height:.55rem;border-radius:50%;background:#f59f00}
.dot.pending{background:#f59f00}
.dot.importing{background:#f59f00}
.dot.done{background:#2f9e44}
.dot.failed{background:#e03131}
.detail{margin:.65rem 0 0;font-size:.9rem;opacity:.75;word-break:break-word}
.note{margin:.5rem 0 0;font-size:.82rem;opacity:.6;word-break:break-word}
.box{margin-top:1rem;padding:1rem;border:1px solid color-mix(in srgb,CanvasText 10%,transparent);border-radius:12px}
.boxTitle{font-weight:600;font-size:.92rem;margin:0 0 .35rem}
.boxHint{margin:0;font-size:.84rem;opacity:.7}
.steps{margin:.55rem 0 .6rem;padding-left:1.25rem;font-size:.82rem;opacity:.75}
.steps li{margin:.18rem 0}
textarea{width:100%;min-height:5.5rem;margin-top:.45rem;padding:.6rem .7rem;border-radius:10px;border:1px solid color-mix(in srgb,CanvasText 16%,transparent);background:Canvas;color:inherit;font:12px/1.5 ui-monospace,SFMono-Regular,Consolas,monospace;resize:vertical}
textarea:focus{outline:none;border-color:color-mix(in srgb,CanvasText 40%,transparent)}
button{margin-top:.75rem;height:2.25rem;padding:0 1rem;border-radius:999px;border:1px solid color-mix(in srgb,CanvasText 18%,transparent);background:Canvas;color:inherit;font:inherit;cursor:pointer}
button:hover{border-color:color-mix(in srgb,CanvasText 35%,transparent)}
button:disabled{opacity:.55;cursor:default}
button.primary{border-color:transparent;background:color-mix(in srgb,CanvasText 90%,Canvas);color:Canvas}
.divider{display:flex;align-items:center;gap:.6rem;margin:1rem 0 .2rem;font-size:.78rem;opacity:.5}
.divider::before,.divider::after{content:"";height:1px;flex:1;background:color-mix(in srgb,CanvasText 12%,transparent)}
.error{margin:.6rem 0 0;font-size:.82rem;color:#e5484d}
</style></head>
<body><main>
<h1>登录 Muse</h1>
<p class="sub">muse.ai 网页账号</p>
<div class="status"><span class="dot" id="dot"></span><span id="title">等待选择登录方式</span></div>
<p class="detail" id="detail">已登录当前浏览器可直接导入 Cookie；否则可打开独立登录窗口重新登录。</p>
<p class="note" id="note" hidden></p>
<section class="box" id="cookieBox">
  <div class="boxTitle">已在这个浏览器登录 Muse？</div>
  <p class="boxHint">Muse 没有授权回调，AgentX 无法直接读取当前浏览器的登录 Cookie。按下面步骤复制一次即可，不用新开窗口：</p>
  <ol class="steps">
    <li>在已登录 muse.ai 的标签页按 F12，切到「网络」并刷新页面</li>
    <li>点任意 muse.ai 请求，在「标头」→「请求标头」中复制 Cookie 冒号后的整段内容</li>
    <li>粘贴到下方，点击「导入登录状态」</li>
  </ol>
  <textarea id="cookieInput" spellcheck="false" placeholder="hatch_sess=...; hatch_vml=...&#10;也支持粘贴 Copy as cURL 内容"></textarea>
  <button id="importBtn" class="primary" type="button">导入登录状态</button>
  <p class="error" id="importMsg" hidden></p>
</section>
<div class="divider" id="orRow">或</div>
<section class="box" id="windowBox">
  <div class="boxTitle">使用独立登录窗口</div>
  <p class="boxHint">独立窗口使用临时资料目录，不会共享当前浏览器的登录状态，需要在新窗口中登录一次 muse.ai。</p>
  <button id="open" type="button">打开独立登录窗口</button>
</section>
</main>
<script>
(function () {
  var id = ${JSON.stringify(String(id || ""))};
  var dot = document.getElementById("dot");
  var title = document.getElementById("title");
  var detail = document.getElementById("detail");
  var note = document.getElementById("note");
  var cookieBox = document.getElementById("cookieBox");
  var windowBox = document.getElementById("windowBox");
  var orRow = document.getElementById("orRow");
  var textarea = document.getElementById("cookieInput");
  var importBtn = document.getElementById("importBtn");
  var importMsg = document.getElementById("importMsg");
  var openBtn = document.getElementById("open");
  var timer = null;
  var stopped = false;
  function stop() { if (timer) { clearTimeout(timer); timer = null; } }
  function schedule() { stop(); if (!stopped) timer = setTimeout(refresh, 1500); }
  function importError(message) {
    if (!message) { importMsg.hidden = true; importMsg.textContent = ""; return; }
    importMsg.hidden = false;
    importMsg.textContent = message;
  }
  function render(s) {
    s = s || {};
    var status = s.status || "waiting";
    stopped = status === "done" || status === "failed";
    dot.className = "dot " + status;
    var showChoices = status === "waiting";
    cookieBox.hidden = !(showChoices || status === "failed");
    windowBox.hidden = !showChoices;
    orRow.hidden = !showChoices;
    if (status === "done") {
      title.textContent = "登录完成";
      detail.textContent = "可以关闭此页面并回到 AgentX。";
    } else if (status === "failed") {
      title.textContent = "登录没有完成";
      detail.textContent = s.error || "找不到这次登录，请回到 AgentX 重新发起。";
    } else if (status === "pending") {
      title.textContent = "请在新打开的浏览器窗口中登录 muse.ai";
      detail.textContent = (s.step || "等你在窗口里登录") + "；登录成功后窗口会自动关闭，AgentX 会自动继续。";
    } else if (status === "importing") {
      title.textContent = s.step || "正在验证浏览器 Cookie";
      detail.textContent = "验证通过并发送测试消息后会自动完成登录，请稍候。";
    } else {
      title.textContent = "等待选择登录方式";
      detail.textContent = "已登录当前浏览器可直接导入 Cookie；否则可打开独立登录窗口重新登录。";
    }
    if (s.note) {
      note.hidden = false;
      note.textContent = "上一次出错：" + s.note;
    } else {
      note.hidden = true;
      note.textContent = "";
    }
    if (stopped) stop();
  }
  function refresh() {
    stop();
    fetch("/api/login/" + encodeURIComponent(id) + "/state", { cache: "no-store" })
      .then(function (r) {
        if (r.status === 404) return { status: "failed", error: "找不到这次登录，请回到 AgentX 重新发起。" };
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.json();
      })
      .then(function (s) { render(s); schedule(); })
      .catch(function () { schedule(); });
  }
  function openWindow() {
    openBtn.disabled = true;
    openBtn.textContent = "正在打开登录窗口…";
    fetch("/api/login/" + encodeURIComponent(id) + "/open", { method: "POST" })
      .then(function () { openBtn.disabled = false; openBtn.textContent = "打开独立登录窗口"; refresh(); })
      .catch(function () { openBtn.disabled = false; openBtn.textContent = "打开独立登录窗口"; refresh(); });
  }
  function submitCookie() {
    var value = textarea.value.trim();
    if (!value) { importError("请先粘贴已登录 muse.ai 请求的 Cookie"); return; }
    importError("");
    importBtn.disabled = true;
    importBtn.textContent = "正在验证…";
    stopped = false;
    render({ status: "importing", step: "正在验证浏览器 Cookie" });
    schedule();
    fetch("/api/login/" + encodeURIComponent(id) + "/import", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ cookie: value })
    })
      .then(function (r) {
        return r.json().catch(function () { return {}; }).then(function (body) {
          if (r.status === 404) return { status: "failed", error: "找不到这次登录，请回到 AgentX 重新发起。" };
          if (!r.ok) return { status: "failed", error: (body && body.error && body.error.message) || ("HTTP " + r.status) };
          return body;
        });
      })
      .then(function (s) {
        importBtn.disabled = false;
        importBtn.textContent = "导入登录状态";
        stopped = false;
        render(s);
        schedule();
      })
      .catch(function () {
        importBtn.disabled = false;
        importBtn.textContent = "导入登录状态";
        importError("导入失败：无法连接本地 Muse 引擎");
        stopped = false;
        refresh();
      });
  }
  openBtn.addEventListener("click", openWindow);
  importBtn.addEventListener("click", submitCookie);
  refresh();
})();
</script></body></html>`
}

const publicLoginState = (state) => {
  if (!state) return null
  return {
    status: state.status,
    ...(state.step ? { step: state.step } : {}),
    ...(state.note ? { note: state.note } : {}),
    ...(state.error ? { error: state.error } : {}),
  }
}

const ALLOWED_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]", "::1"])
const LOOPBACK_IPV4 = /^127(?:\.\d{1,3}){3}$/

function parseAllowedHosts(value) {
  const out = new Set()
  if (!value) return out
  const items = typeof value === "string" ? value.split(",") : value
  for (const item of items) {
    const raw = String(item || "").trim().toLowerCase()
    if (!raw) continue
    try {
      out.add(new URL(`http://${raw}`).hostname.toLowerCase())
    } catch {
      out.add(raw)
    }
  }
  return out
}

function checkHost(req, extraAllowed = null) {
  const host = String(req.headers.host || "").trim()
  if (!host) return
  let hostname = ""
  try {
    hostname = new URL(`http://${host}`).hostname.toLowerCase()
  } catch {
    throw new HttpError(421, "host not allowed", "host_not_allowed")
  }
  if (ALLOWED_HOSTS.has(hostname) || LOOPBACK_IPV4.test(hostname) || extraAllowed?.has(hostname)) return
  throw new HttpError(421, "host not allowed", "host_not_allowed")
}

export function createServer({ muse, logins, store, key, port = 18611, log = () => {}, onActivity = () => {}, onShutdown = () => {}, readUsage = (a, maxAgeMs) => muse.readUsage(a, { maxAgeMs }).catch(() => null), site = muse?.site, allowBrowser = isAllowedBrowser, allowedHosts = "", heartbeatMs = 15_000, waitHeartbeatMs = 5_000, waitHeartbeat = false }) {
  const extraHosts = parseAllowedHosts(allowedHosts)
  const busy = new Set()
  const refreshing = new Map()
  const tasks = new Map()
  const usageWakes = new Set()
  let closed = false

  // 账号浏览器闲置关闭后没有内存里的额度读数：后台唤醒一次并读取，GET /v1/usage 立即返回 notRead，
  // 前端会在后台轮询，读取完成后自动展示额度。
  function wakeForUsage(acct) {
    if (usageWakes.has(acct.id)) return
    usageWakes.add(acct.id)
    Promise.resolve()
      .then(() => muse.warm(acct))
      .then(() => readUsage(acct, 0))
      .catch((err) => log(`usage wake failed account=${acct.id} reason=${redact(err?.message || err)}`))
      .finally(() => usageWakes.delete(acct.id))
  }

  function authorize(req) {
    const header = String(req.headers.authorization || "")
    const token = header.startsWith("Bearer ") ? header.slice(7).trim() : ""
    if (!token || !same(token, key)) throw new HttpError(401, "bad engine key", "engine_key_invalid")
  }

  function account(req) {
    const id = String(req.headers["x-muse-account"] || "").trim()
    if (!id) throw new HttpError(400, "missing X-Muse-Account", "account_missing")
    const item = store.get(id)
    if (!item) throw new HttpError(401, "unknown account; sign in again", "account_unknown")
    return item
  }

  async function chat(req, res, meta) {
    const payload = await body(req)
    const acct = account(req)
    meta.account = acct.id
    if (payload.n != null && (!Number.isInteger(payload.n) || payload.n < 1 || payload.n > 1)) {
      throw new HttpError(400, "muse-web only supports n=1", "unsupported_parameter")
    }
    if (payload.response_format && typeof payload.response_format === "object" && (payload.response_format.type === "json_object" || payload.response_format.type === "json_schema")) {
      throw new HttpError(400, "muse-web does not support structured response_format; use prompt instructions or tool_calls instead", "unsupported_parameter")
    }
    const toolNote = toolsPrompt(payload.tools, payload.tool_choice)
    const requiredTool = toolChoiceRequired(payload.tools, payload.tool_choice)
    const requiredName = toolChoiceName(payload.tools, payload.tool_choice)
    let prompt
    try {
      prompt = buildPrompt(payload.messages, { reserveChars: toolNote ? toolNote.length + 2 : 0 })
    } catch (err) {
      if (err instanceof PromptError) throw new HttpError(400, err.message, "invalid_request")
      throw err
    }
    if (toolNote) prompt = { ...prompt, full: `${prompt.full}\n\n${toolNote}`, last: prompt.last && `${prompt.last}\n\n${TOOLS_REMINDER}` }
    if (busy.has(acct.id)) throw new HttpError(429, "account busy", "account_busy", 1)
    busy.add(acct.id)
    const session = String(req.headers["x-muse-session"] || req.headers["x-magpie-session"] || "").trim()
    meta.session = session
    // Each conversation has its own thread; the engine checks its prefixKey before continuing.
    const continuing = !!(session && prompt.turns > 1)
    const timing = {}
    const stream = payload.stream !== false
    const id = `chatcmpl-${randomUUID()}`
    const created = Math.floor(Date.now() / 1000)
    const ac = new AbortController()
    let started = false
    let text = ""
    let keepAliveTimer = null
    let waitTimer = null
    let waitStarted = false
    const stopWaitTimer = () => {
      if (waitTimer) {
        clearInterval(waitTimer)
        waitTimer = null
      }
    }
    const stopTimers = () => {
      stopWaitTimer()
      if (keepAliveTimer) {
        clearInterval(keepAliveTimer)
        keepAliveTimer = null
      }
    }
    res.on("close", () => {
      if (!res.writableFinished) ac.abort()
      stopTimers()
    })
    const chunk = (delta, finish = null) =>
      `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created, model: MODEL, choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
    const begin = () => {
      if (started) return
      res.writeHead(200, { "content-type": "text/event-stream; charset=utf-8", "cache-control": "no-cache", connection: "keep-alive" })
      res.write(chunk({ role: "assistant", content: "" }))
      started = true
      if (stream && heartbeatMs > 0 && !keepAliveTimer) {
        keepAliveTimer = setInterval(() => {
          if (!res.writableEnded && !res.destroyed && !ac.signal.aborted) {
            res.write(": keep-alive\n\n")
          }
        }, heartbeatMs)
        keepAliveTimer.unref?.()
      }
    }
    const wantWaitHeartbeat = stream && waitHeartbeatMs > 0 && (waitHeartbeat || req.headers["x-muse-wait-heartbeat"] === "1")
    if (wantWaitHeartbeat) {
      waitTimer = setInterval(() => {
        if (ac.signal.aborted || res.writableEnded || res.destroyed) {
          stopWaitTimer()
          return
        }
        if (!started) {
          begin()
          waitStarted = true
          res.write(chunk({ reasoning_content: "等待 muse.ai 响应中…\n" }))
        } else if (waitStarted) {
          res.write(chunk({ reasoning_content: "…" }))
        } else {
          stopWaitTimer()
        }
      }, waitHeartbeatMs)
      waitTimer.unref?.()
    }
    const cleanText = (s, copyOnly) => {
      const noArt = stripMuseArtifacts(s)
      return toolNote ? stripLabels(noArt, copyOnly) : noArt
    }
    // With tools, text goes out a whole line at a time, UI copy labels left out, and from the
    // first "<", "{" or "`" on it is held back: that may open a tool call.
    let shown = ""
    // A required tool must be parsed before any text goes out; otherwise the client would see a
    // normal answer and never learn that the tool was expected.
    let holding = !!requiredTool
    let pending = ""
    try {
      for await (const delta of muse.chat(acct, prompt, {
        conversation: session,
        continuing,
        prefixKey: prompt.prefixKey,
        nextPrefixKey: prompt.nextPrefixKey,
        signal: ac.signal,
        timing,
        expectTools: !!toolNote,
      })) {
        text += delta
        if (delta) stopWaitTimer()
        if (!stream || holding) continue
        let piece = delta
        if (toolNote) {
          pending += delta
          const at = pending.search(/[<{`]/)
          if (at !== -1) {
            piece = pending.slice(0, at)
            holding = true
          } else {
            const nl = pending.lastIndexOf("\n")
            if (nl === -1) continue
            piece = pending.slice(0, nl + 1)
            pending = pending.slice(nl + 1)
          }
          piece = cleanText(piece, true)
        }
        if (!piece) continue
        stopWaitTimer()
        begin()
        res.write(chunk({ content: piece }))
        shown += piece
      }
      if (ac.signal.aborted) {
        await muse.closeTab(acct.id, session).catch(() => {})
        meta.reason = "client_aborted"
        return
      }
      let rawWhole = timing.text || text
      let parsed = toolNote ? parseToolCalls(rawWhole, payload.tools) : { calls: [], content: rawWhole }
      let calls = parsed.calls
      let content = stripMuseArtifacts(parsed.content)
      let whole = stripMuseArtifacts(rawWhole)
      const satisfied = () => requiredTool === "required"
        ? calls.length > 0
        : !requiredTool || calls.some((c) => c.name === requiredTool)
      if (requiredTool && !satisfied() && session) {
        // One repair turn: the model answered with prose although the client required a tool.
        const canContinue = typeof muse.hasThread === "function" ? muse.hasThread(acct.id, session) : true
        const hint = requiredName ? `请只输出一个 tool_call 代码块调用工具 ${requiredName}` : "请只输出一个 tool_call 代码块"
        const repair = `你刚才没有按格式调用工具。${hint}，里面是一个 JSON 对象：{"name": "${requiredName || "工具名"}", "arguments": {参数}}。不要输出其他文字。`
        const repairPrompt = canContinue
          ? { full: repair, last: repair, turns: 1 }
          : { full: `${prompt.full}\n\n${repair}`, last: repair, turns: 1 }
        let repaired = ""
        try {
          for await (const delta of muse.chat(acct, repairPrompt, {
            conversation: session,
            continuing: canContinue,
            prefixKey: canContinue ? prompt.nextPrefixKey : "",
            nextPrefixKey: prompt.nextPrefixKey,
            signal: ac.signal,
            timing: {},
            expectTools: true,
          })) repaired += delta
          if (ac.signal.aborted) {
            await muse.closeTab(acct.id, session).catch(() => {})
            meta.reason = "client_aborted"
            return
          }
          const again = parseToolCalls(repaired, payload.tools)
          if (again.calls.length) {
            calls = again.calls
            content = stripMuseArtifacts(again.content)
            whole = stripMuseArtifacts(repaired)
            text = repaired
          }
        } catch (err) {
          if (err instanceof AuthError || err instanceof QuotaError) throw err
          // Keep the first answer; the 422 below still tells the client the contract was missed.
        }
      }
      if (requiredTool && !satisfied()) {
        throw new HttpError(422, "model did not call the required tool", "tool_call_not_parsed")
      }
      const toolCalls = calls.map((c) => ({ id: `call_${randomUUID().replaceAll("-", "").slice(0, 24)}`, type: "function", function: c }))
      const finish = toolCalls.length ? "tool_calls" : "stop"
      if (toolNote) meta.tools = `${functions(payload.tools).length}→${toolCalls.map((c) => c.function.name).join(",") || "text"}`
      if (!stream) {
        const message = { role: "assistant", content: toolCalls.length ? content || null : whole }
        if (toolCalls.length) message.tool_calls = toolCalls
        json(res, 200, { id, object: "chat.completion", created, model: MODEL, choices: [{ index: 0, message, finish_reason: finish }] })
        return
      }
      stopWaitTimer()
      begin()
      // what is left of the text: past what streamed, aligned even if settle() restyled a prefix
      const rest = cleanText(toolCalls.length ? content : whole, toolCalls.length === 0)
      let more = ""
      if (rest.startsWith(shown)) {
        more = rest.slice(shown.length)
      } else if (shown.length < rest.length) {
        let i = 0
        while (i < shown.length && shown[i] === rest[i]) i++
        more = rest.slice(i)
      }
      if (more) res.write(chunk({ content: more }))
      toolCalls.forEach((c, index) => {
        res.write(chunk({ tool_calls: [{ index, id: c.id, type: "function", function: { name: c.function.name, arguments: "" } }] }))
        res.write(chunk({ tool_calls: [{ index, function: { arguments: c.function.arguments } }] }))
      })
      res.write(chunk({}, finish))
      res.end("data: [DONE]\n\n")
    } catch (err) {
      if (!(err instanceof HttpError)) await muse.closeTab(acct.id, session).catch(() => {})
      if (err instanceof QuotaError) {
        setTimeout(() => { if (!closed) readUsage(acct, 0) }, 1500).unref?.()
      }
      if (!started) {
        if (err instanceof HttpError) throw err
        if (err instanceof AuthError) throw new HttpError(401, err.message, "session_expired")
        if (err instanceof QuotaError) throw new HttpError(429, err.message, "quota_spent", 60)
        if (err instanceof PromptTooLongError) throw new HttpError(413, err.message, "prompt_too_long")
        const [code, retryAfter] = generationCode(err)
        throw new HttpError(503, err.message || "engine unavailable", code, retryAfter)
      }
      const streamCode = err instanceof HttpError
        ? (err.code || "stream_interrupted")
        : err instanceof AuthError
          ? "session_expired"
          : err instanceof QuotaError
            ? "quota_spent"
            : err instanceof PromptTooLongError
              ? "prompt_too_long"
              : "stream_interrupted"
      const streamType = err instanceof HttpError && err.status < 500
        ? "invalid_request_error"
        : err instanceof AuthError
          ? "authentication_error"
          : err instanceof QuotaError
            ? "rate_limit_error"
            : err instanceof PromptTooLongError
              ? "invalid_request_error"
              : "engine_error"
      meta.reason = redact(err.message)
      if (!res.writableEnded && !res.destroyed) {
        res.write(`data: ${JSON.stringify({ error: { message: redact(err.message), type: streamType, code: streamCode } })}\n\n`)
        res.end("data: [DONE]\n\n")
      }
    } finally {
      stopTimers()
      busy.delete(acct.id)
      // what the answer spent shows on the card soon after, read at most every 2 minutes
      if (!ac.signal.aborted) setTimeout(() => { if (!closed) readUsage(acct, USAGE_AFTER_CHAT_MS) }, 1500).unref?.()
      meta.timing = [
        timing.how && `tab=${timing.how}`,
        timing.sent && `sent=${timing.sent}`,
        timing.tabMs != null && `page=${timing.tabMs}ms`,
        timing.firstMs != null && `first=${timing.firstMs}ms`,
      ].filter(Boolean).join(" ")
    }
  }

  async function refresh(req, res, meta) {
    const acct = account(req)
    meta.account = acct.id
    try {
      let run = refreshing.get(acct.id)
      if (!run) {
        run = renewSession(site, acct.cookies, acct.cookies_exp, { fetchImpl: muse.fetchImpl, wakeVm: false })
          .then(async (renewed) => {
            if (store.update(acct.id, renewed.cookies, renewed.cookies_exp, "", acct.generation) !== false) {
              const fresh = store.get(acct.id)
              if (fresh) await muse.pushCookies?.(fresh).catch(() => {})
            }
            return renewed
          })
          .finally(() => {
            if (refreshing.get(acct.id) === run) refreshing.delete(acct.id)
          })
        refreshing.set(acct.id, run)
      }
      const renewed = await run
      json(res, 200, { expires: expiryMs(renewed.cookies_exp) })
    } catch (err) {
      if (err instanceof AuthError) throw new HttpError(401, err.message, "session_expired")
      const [code, retryAfter] = generationCode(err)
      throw new HttpError(503, err.message, code, retryAfter)
    }
  }

  function pruneTasks() {
    const now = Date.now()
    for (const [id, task] of tasks) {
      if (now - task.startedAt > 2 * 3600_000) tasks.delete(id)
    }
    if (tasks.size > 40) {
      const done = [...tasks.values()]
        .filter((task) => task.status === "completed" || task.status === "failed")
        .sort((a, b) => a.startedAt - b.startedAt)
      while (tasks.size > 40 && done.length) tasks.delete(done.shift().id)
    }
  }

  async function images(req, res, meta) {
    authorize(req)
    const acct = account(req)
    meta.account = acct.id
    const started = Date.now()
    const payload = await body(req)
    const promptText = String(payload.prompt ?? "").trim()
    if (!promptText) throw new HttpError(400, "prompt 不能为空", "invalid_request")
    const n = Math.max(1, Math.min(4, Number.parseInt(payload.n, 10) || 1))
    const built = buildImagePrompt({
      prompt: promptText,
      size: payload.size,
      aspect_ratio: payload.aspect_ratio,
      extra: payload.extra,
    })
    const timeoutSec = Math.max(30, Math.min(600, Number.parseInt(payload.timeout, 10) || 240))
    const format = String(payload.response_format || "b64_json").trim().toLowerCase()
    const data = []
    for (let i = 0; i < n; i++) {
      const fresh = store.get(acct.id) || acct
      const out = await generateMedia(muse, fresh, built, "image", { timeoutMs: timeoutSec * 1000 })
      const b64 = out.bytes.toString("base64")
      const mime = out.mime || "image/png"
      data.push(
        format === "url"
          ? { url: `data:${mime};base64,${b64}`, mime_type: mime, revised_prompt: built }
          : { b64_json: b64, mime_type: mime, revised_prompt: built },
      )
      meta.timing = `images=${i + 1}/${n} ${Date.now() - started}ms`
    }
    json(res, 200, { created: Math.floor(Date.now() / 1000), data })
  }

  async function videos(req, res, meta) {
    authorize(req)
    const acct = account(req)
    meta.account = acct.id
    const payload = await body(req)
    const promptText = String(payload.prompt ?? "").trim()
    if (!promptText) throw new HttpError(400, "prompt 不能为空", "invalid_request")
    const seconds = videoSeconds(payload.duration != null && payload.duration !== "" ? payload.duration : payload.seconds)
    const built = buildVideoPrompt({
      prompt: promptText,
      size: payload.size,
      aspect_ratio: payload.aspect_ratio,
      seconds,
      resolution: payload.resolution,
      extra: payload.extra,
    })
    const id = `vid-${randomUUID().replaceAll("-", "").slice(0, 20)}`
    const task = {
      id,
      object: "video",
      model: String(payload.model || "muse-video"),
      status: "queued",
      progress: 0,
      created_at: Math.floor(Date.now() / 1000),
      completed_at: null,
      startedAt: Date.now(),
      seconds,
      size: payload.size || null,
      prompt: built,
      account: acct.id,
      bytes: null,
      mime: null,
      error: null,
    }
    tasks.set(id, task)
    pruneTasks()
    const timeoutMs = seconds <= 12 ? 420_000 : seconds <= 20 ? 600_000 : 840_000
    void (async () => {
      task.status = "processing"
      task.progress = 15
      const at = new Date().toTimeString().slice(0, 8)
      try {
        const fresh = store.get(acct.id) || acct
        const out = await generateMedia(muse, fresh, built, "video", {
          timeoutMs,
          onProgress: (p) => {
            task.progress = Math.max(task.progress || 0, Math.min(95, Number(p) || 0))
          },
        })
        task.bytes = out.bytes
        task.mime = out.mime || "video/mp4"
        task.status = "completed"
        task.progress = 100
        task.completed_at = Math.floor(Date.now() / 1000)
        log(`${at} video account=${acct.id} task=${id} completed ${out.bytes.length} bytes ${Date.now() - task.startedAt}ms`)
      } catch (err) {
        task.status = "failed"
        task.progress = 100
        task.completed_at = Math.floor(Date.now() / 1000)
        task.error = redact(err?.message || String(err))
        log(`${at} video account=${acct.id} task=${id} failed reason=${task.error}`)
      }
    })()
    json(res, 200, { id, task_id: id, object: "video.task", status: "queued", progress: 0, created_at: task.created_at })
  }

  const routes = {
    // browser.isolated: the engine's browser runs from its own app copy, so the daily Chrome
    // keeps its Dock icon and can still be opened (issue #15). null until the first launch.
    "GET /v1/health": (req, res) => json(res, 200, { ok: true, engine: "agentx-muse", version: VERSION, accounts: store.count(), browser: browserStatus() }),
    "GET /v1/models": (req, res) => {
      authorize(req)
      json(res, 200, {
        object: "list",
        data: [
          { id: MODEL, object: "model", owned_by: "muse.ai" },
          { id: "muse-image", object: "model", owned_by: "muse.ai" },
          { id: "muse-video", object: "model", owned_by: "muse.ai" },
        ],
      })
    },
    "POST /v1/images/generations": async (req, res, meta) => {
      await images(req, res, meta)
    },
    "POST /v1/videos": async (req, res, meta) => {
      await videos(req, res, meta)
    },
    // Account handles only: a connector edition needs to let the user pick one without reading
    // the engine's accounts.json or any cookie.
    "GET /v1/accounts": (req, res) => {
      authorize(req)
      const accounts = store.handles().map((id) => {
        const account = store.get(id)
        return { id, label: account.label || "", expires: expiryMs(account.cookies_exp) }
      })
      json(res, 200, { accounts })
    },
    "POST /v1/chat/completions": async (req, res, meta) => {
      authorize(req)
      await chat(req, res, meta)
    },
    "POST /v1/session/refresh": async (req, res, meta) => {
      authorize(req)
      await refresh(req, res, meta)
    },
    // The account's meters as muse.ai's settings page shows them, read in its browser context;
    // the plan line also says whether the next message is quick (page ready) or has to wake it.
    // A reading older than USAGE_STALE_MS is renewed: waited for when there is none yet.
    "GET /v1/usage": async (req, res, meta) => {
      authorize(req)
      const acct = account(req)
      meta.account = acct.id
      let u = muse.usageOf(acct.id)
      const { ready } = muse.state(acct.id)
      if ((!u || Date.now() - u.at > USAGE_STALE_MS) && !ready && !busy.has(acct.id)) {
        wakeForUsage(acct)
      }
      if (ready && !busy.has(acct.id) && (!u || Date.now() - u.at > USAGE_STALE_MS)) {
        const reading = readUsage(acct, USAGE_STALE_MS)
        // under the plugin's 10 s for an engine call; a slower reading shows on the next ask
        if (!u) {
          let timer
          try {
            u = await Promise.race([
              reading,
              new Promise((r) => { timer = setTimeout(r, 8000) }),
            ]) || muse.usageOf(acct.id)
          } finally {
            clearTimeout(timer)
          }
        }
      }
      const status = busy.has(acct.id)
        ? "正在回答"
        : ready
          ? "已就绪"
          : usageWakes.has(acct.id)
            ? "正在唤醒账号读取额度"
            : "闲置，下一条约需 30 秒唤醒"
      const expires = expiryMs(acct.cookies_exp)
      json(res, 200, {
        plan: `${u?.plan || "muse.ai"} · ${status}`,
        windows: u?.windows || [],
        ...(!u ? { notRead: true } : {}),
        ...(acct.label ? { user: acct.label } : {}),
        ...(expires ? { until: new Date(expires).toISOString() } : {}),
        ...(u?.asOf || u?.at ? { asOf: u.asOf || new Date(u.at).toISOString() } : {}),
        ...(u ? { stale: !!u.stale || !ready || !u.at || Date.now() - u.at >= USAGE_STALE_MS } : {}),
      })
    },
    "POST /v1/shutdown": (req, res) => {
      authorize(req)
      json(res, 200, { ok: true })
      res.once("finish", () => onShutdown())
    },
    "POST /v1/login": async (req, res) => {
      authorize(req)
      // The plugin sends the browser the person picked; an older caller sends no body at all.
      const { browser } = await body(req)
      const picked = typeof browser === "string" ? browser.trim() : ""
      if (picked && !allowBrowser(picked)) {
        throw new HttpError(400, "browser path is not allowed", "invalid_browser")
      }
      const id = await logins.create(picked)
      const actualPort = server.address()?.port || port
      json(res, 200, { id, url: `http://127.0.0.1:${actualPort}/login/${id}`, status: "waiting" })
    },
  }

  const server = http.createServer(async (req, res) => {
    const t0 = Date.now()
    let url = null
    let trackActivity = false
    const meta = { account: "", session: "", reason: "", timing: "" }
    try {
      checkHost(req, extraHosts)
      try {
        url = new URL(req.url, "http://127.0.0.1")
      } catch {
        throw new HttpError(400, "invalid request URL", "invalid_url")
      }
      trackActivity = !isBackgroundPath(url.pathname)
      if (trackActivity) onActivity(url.pathname)
      const route = routes[`${req.method} ${url.pathname}`]
      let m
      if (route) await route(req, res, meta)
      else if (req.method === "GET" && (m = url.pathname.match(/^\/v1\/videos\/([\w-]+)\/content$/))) {
        authorize(req)
        const task = tasks.get(m[1])
        if (!task) throw new HttpError(404, "task 不存在", "task_not_found")
        meta.account = task.account || ""
        if (task.status !== "completed" || !task.bytes) {
          throw new HttpError(409, task.error || "视频任务尚未完成", "task_not_completed")
        }
        res.writeHead(200, {
          "content-type": task.mime || "video/mp4",
          "content-length": task.bytes.length,
          "cache-control": "no-store",
        })
        res.end(task.bytes)
      } else if (req.method === "GET" && (m = url.pathname.match(/^\/v1\/videos\/([\w-]+)$/))) {
        authorize(req)
        const task = tasks.get(m[1])
        if (!task) throw new HttpError(404, "task 不存在", "task_not_found")
        meta.account = task.account || ""
        json(res, 200, {
          id: task.id,
          task_id: task.id,
          object: "video",
          model: task.model,
          status: task.status,
          progress: task.progress || 0,
          created_at: task.created_at,
          ...(task.completed_at ? { completed_at: task.completed_at } : {}),
          seconds: task.seconds,
          ...(task.size ? { size: task.size } : {}),
          ...(task.error ? { error: task.error } : {}),
        })
      } else if (req.method === "GET" && (m = url.pathname.match(/^\/api\/login\/([\w-]+)\/state$/))) {
        const state = publicLoginState(logins.status(m[1]))
        if (!state) throw new HttpError(404, "no such login", "login_not_found")
        json(res, 200, state)
      } else if (req.method === "POST" && (m = url.pathname.match(/^\/api\/login\/([\w-]+)\/open$/))) {
        // 本地授权页面调用；一次性随机 id 即凭证，仅在本机回环地址可达。
        const state = await logins.open(m[1])
        if (!state) throw new HttpError(404, "no such login", "login_not_found")
        json(res, 200, publicLoginState(logins.status(m[1])))
      } else if (req.method === "POST" && (m = url.pathname.match(/^\/api\/login\/([\w-]+)\/import$/))) {
        // 用户从已登录的浏览器复制 Cookie 后导入，不新开浏览器窗口；Cookie 仅在本机引擎内校验与保存。
        const { cookie } = await body(req, 64 << 10)
        if (typeof cookie !== "string" || !cookie.trim()) throw new HttpError(400, "Cookie 不能为空", "invalid_cookie")
        if (cookie.length > 32_768) throw new HttpError(413, "Cookie 过长", "cookie_too_long")
        if (typeof logins.importCookies !== "function") throw new HttpError(501, "当前引擎不支持导入 Cookie", "import_unsupported")
        const state = await logins.importCookies(m[1], cookie)
        if (!state) throw new HttpError(404, "no such login", "login_not_found")
        json(res, 200, publicLoginState(logins.status(m[1])))
      } else if (req.method === "POST" && (m = url.pathname.match(/^\/v1\/login\/([\w-]+)\/cancel$/))) {
        authorize(req)
        const cancelled = typeof logins.cancel === "function" ? logins.cancel(m[1]) : false
        json(res, 200, { ok: true, cancelled })
      } else if (req.method === "GET" && (m = url.pathname.match(/^\/v1\/login\/([\w-]+)$/))) {
        authorize(req)
        const state = logins.status(m[1])
        if (!state) throw new HttpError(404, "no such login", "login_not_found")
        json(res, 200, state)
      } else if (req.method === "GET" && (m = url.pathname.match(/^\/login\/([\w-]+)$/))) {
        const html = loginPage(m[1])
        res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" })
        res.end(html)
      } else throw new HttpError(404, "not found", "not_found")
    } catch (err) {
      let status = err instanceof HttpError ? err.status : 500
      let code = err instanceof HttpError ? err.code : ""
      let retryAfter = err instanceof HttpError ? err.retryAfter : 0
      if (!(err instanceof HttpError)) {
        if (err instanceof AuthError) {
          status = 401
          code = "session_expired"
        } else if (err instanceof QuotaError) {
          status = 429
          code = "quota_spent"
          retryAfter = 60
        } else if (err instanceof PromptTooLongError) {
          status = 413
          code = "prompt_too_long"
        } else if (err instanceof GenerationError) {
          status = 503
          ;[code, retryAfter] = generationCode(err)
        }
      }
      meta.reason = redact(err.message)
      if (!res.headersSent) fail(res, status, err.message, { code, retryAfter })
      else if (!res.writableEnded) res.end()
    } finally {
      if (trackActivity) onActivity(url.pathname)
      const at = new Date().toTimeString().slice(0, 8)
      const who = meta.account ? ` account=${meta.account}` : ""
      const ses = meta.session ? ` session=${meta.session.slice(0, 12)}` : ""
      log(`${at} ${res.statusCode} ${req.method} ${url?.pathname || req.url || "/"}${who}${ses} ${Date.now() - t0}ms${meta.timing ? ` ${meta.timing}` : ""}${meta.tools ? ` tools=${meta.tools}` : ""}${meta.reason ? ` reason=${meta.reason}` : ""}`)
    }
  })
  server.on("close", () => { closed = true })
  server.requestTimeout = 0
  server.headersTimeout = 30_000
  return server
}
