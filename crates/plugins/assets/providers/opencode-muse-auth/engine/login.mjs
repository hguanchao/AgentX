// Sign-in in a visible browser window with a throwaway profile. Done when muse.ai has set the
// core cookies and /api/session accepts them; the cookies (httpOnly included) are read through
// CDP, never typed or seen by the user. Signing in sets only hatch_sess and the device cookie and
// leaves the user on the home page; the gateway and VM cookies come once the chat page loads,
// so the window is sent there.
//
// AgentX 里登录入口以「授权页面链接」呈现（对齐 WorkBuddy）：create() 只登记会话并返回链接，
// 用户点击/复制打开本地链接后，页面调用 open() 才拉起浏览器窗口并开始轮询。
import { randomBytes } from "node:crypto"
import { existsSync, rmSync } from "node:fs"
import path from "node:path"
import { launchBrowser } from "./browser.mjs"
import { CDP, httpJSON } from "./cdp.mjs"
import { ESSENTIAL, renewSession } from "./muse.mjs"

// A sign-in window needs a desktop. Linux servers and SSH sessions often have none.
export function noDesktop(platform = process.platform, env = process.env) {
  return platform === "linux" && !env.DISPLAY && !env.WAYLAND_DISPLAY
}

// 解析用户从当前浏览器复制的 Cookie：支持裸 Cookie 字符串、`Cookie: ...` 请求标头，
// 以及「Copy as cURL」里的 `-H 'cookie: ...'` / `-b '...'`。只取键值，不记录原文。
export function parseCookieInput(raw) {
  const input = String(raw || "").trim()
  if (!input) return {}
  let text = input
  if (/^cookie\s*:/i.test(text) && !text.includes("\n")) {
    text = text.replace(/^cookie\s*:\s*/i, "")
  } else if (!/^[^=\s;]+=/.test(text)) {
    const curlHeader = input.match(/(?:-H|--header)\s+(['"])cookie:\s*([\s\S]*?)\1/i)
    const curlCookie = input.match(/(?:-b|--cookie)\s+(['"])([\s\S]*?)\1/i)
    const headerLine = input.match(/(?:^|\r?\n)cookie:\s*([^\r\n]+)/i)
    text = curlHeader?.[2] || curlCookie?.[2] || headerLine?.[1] || text.replace(/^cookie:\s*/i, "")
  }
  const cookies = {}
  for (const part of text.split(";")) {
    const index = part.indexOf("=")
    if (index <= 0) continue
    const name = part.slice(0, index).trim()
    const value = part.slice(index + 1).trim()
    if (!name || !value || /[\s;]/.test(name)) continue
    cookies[name] = value
  }
  return cookies
}

export class Logins {
  constructor({ site, executable, appCacheDir, dir, proxy = "", fetchImpl = fetch, everyMs = 2000, limitMs = 15 * 60_000, waitLimitMs = 5 * 60_000, headless = false, onDone }) {
    this.site = site.replace(/\/+$/, "")
    this.host = new URL(this.site).hostname
    Object.assign(this, { executable, appCacheDir, dir, proxy, fetchImpl, everyMs, limitMs, waitLimitMs, headless, onDone })
    this.runs = new Map() // id → {status, step, handle?, expires?, error?, stop?}
  }

  // 登记一次登录会话，不立即弹出浏览器窗口。
  create(browser = "") {
    const id = randomBytes(9).toString("base64url")
    const run = {
      status: "waiting",
      step: "等待打开授权页面",
      browser: String(browser || "").trim(),
      createdAt: Date.now(),
      stopped: false,
    }
    this.runs.set(id, run)
    return id
  }

  // 用户打开授权链接后调用；重复调用不会重复开窗口。
  open(id) {
    const run = this.runs.get(id)
    if (!run) return null
    if (this.expire(run)) return this.status(id)
    if (run.launching) return run.launching.then(() => this.status(id))
    if (run.status !== "waiting") return this.status(id)
    run.step = "正在打开浏览器登录窗口"
    run.launching = this.launch(run, id)
      .catch((err) => this.fail(run, err?.message || String(err)))
      .finally(() => {
        run.launching = null
      })
    return run.launching.then(() => this.status(id))
  }

  // Closes every sign-in window still open, e.g. when the engine stops.
  stopAll() {
    for (const run of this.runs.values()) {
      run.stopped = true
      if (run.status === "done" || run.status === "failed") continue
      if (typeof run.stop === "function") run.stop("引擎停止了，登录没有完成")
      else this.fail(run, "引擎停止了，登录没有完成")
    }
  }

  // 用户已在自己常用的浏览器里登录 muse.ai 时，可直接粘贴请求 Cookie 导入，
  // 无需再弹出独立登录窗口。失败时保留同一会话 id，允许修正 Cookie 后重试。
  async importCookies(id, raw) {
    const run = this.runs.get(id)
    if (!run) return null
    if (run.status === "done") return this.status(id)
    run.stopped = true
    if (typeof run.cleanup === "function") run.cleanup()
    run.cleanup = undefined
    run.stop = undefined
    const cookies = parseCookieInput(raw)
    if (!cookies.hatch_sess) {
      this.fail(run, "Cookie 中缺少 hatch_sess，请复制请求标头里的完整 Cookie")
      return this.status(id)
    }
    if (Object.keys(cookies).length > 80) {
      this.fail(run, "Cookie 条目过多，请只复制 muse.ai 请求的 Cookie")
      return this.status(id)
    }
    Object.assign(run, { status: "importing", step: "正在验证浏览器 Cookie", error: undefined, note: undefined })
    try {
      const renewed = await renewSession(this.site, cookies, {}, { fetchImpl: this.fetchImpl, wakeVm: true })
      if (run.status !== "importing") return this.status(id)
      run.step = "已导入 Cookie，正在发送测试消息确认账号"
      const saved = await this.onDone(renewed.cookies, renewed.cookies_exp, renewed.label, renewed.vm)
      if (run.status !== "importing") return this.status(id)
      Object.assign(run, { status: "done", handle: saved.handle, expires: saved.expires, label: saved.label, step: undefined, error: undefined })
    } catch (err) {
      if (run.status === "importing") this.fail(run, `导入 Cookie 失败：${err?.message || err}`)
    }
    return this.status(id)
  }

  // 用户在 AgentX 取消登录时调用：关闭已打开的登录窗口并结束会话。
  cancel(id) {
    const run = this.runs.get(id)
    if (!run) return false
    if (run.status === "done" || run.status === "failed") return false
    run.stopped = true
    if (typeof run.stop === "function") run.stop("登录已取消")
    else this.fail(run, "登录已取消")
    return true
  }

  fail(run, message) {
    if (run.status === "done" || run.status === "failed") return
    Object.assign(run, { status: "failed", error: message, step: undefined })
    if (typeof run.cleanup === "function") run.cleanup()
  }

  expire(run) {
    if (run.status === "waiting" && Date.now() - run.createdAt > this.waitLimitMs) {
      this.fail(run, "登录超时")
      return true
    }
    return false
  }

  async openChat(port) {
    const list = await httpJSON(`http://127.0.0.1:${port}/json/list`, 2000)
    const tab = list.find((t) => t.type === "page")
    if (!tab) return
    const page = await CDP.connect(tab.webSocketDebuggerUrl)
    try {
      await page.send("Page.navigate", { url: `${this.site}/thread/new` })
    } finally {
      page.close()
    }
  }

  async launch(run, id) {
    const profileDir = path.join(this.dir, id)
    if (!this.headless && noDesktop()) {
      this.fail(run, "这台 Linux 没有图形桌面（DISPLAY / WAYLAND_DISPLAY 都没设），弹不出登录窗口；请在有桌面的会话里登录")
      return
    }
    // The browser chosen in the sign-in prompt applies to this window only; anything else keeps
    // the engine's own default (MUSE_WEB_CHROME, then Chrome, Edge, Chromium, Brave).
    const chosen = String(run.browser || "").trim()
    const executable = chosen || this.executable
    if (chosen && !existsSync(chosen)) {
      this.fail(run, `指定的浏览器不存在: ${chosen}`)
      return
    }
    let opened
    try {
      opened = await launchBrowser({ executable, profileDir, appCacheDir: this.appCacheDir, headless: this.headless, proxy: this.proxy, url: `${this.site}/` })
    } catch (err) {
      try { rmSync(profileDir, { recursive: true, force: true, maxRetries: 3 }) } catch {}
      this.fail(run, `打不开浏览器: ${err.message}`)
      return
    }
    if (run.stopped || run.status !== "waiting") {
      await opened.close().catch(() => {})
      try { rmSync(profileDir, { recursive: true, force: true, maxRetries: 3 }) } catch {}
      return
    }
    run.status = "pending"
    run.step = "等你在窗口里登录"
    let closed = false
    let timer = null
    const close = () => {
      if (closed) return
      closed = true
      if (timer) clearInterval(timer)
      opened.close().then(() => rmSync(profileDir, { recursive: true, force: true, maxRetries: 3 })).catch(() => {})
    }
    const finish = (fields) => {
      if (run.status !== "pending") return
      Object.assign(run, fields)
      close()
    }
    run.cleanup = close
    run.stop = (reason) => finish({ status: "failed", error: reason || "登录已取消" })
    opened.proc.on("exit", () => { if (!closed) finish({ status: "failed", error: "登录窗口在登录完成前被关掉了" }) })
    const started = Date.now()
    let busy = false
    let sentToChat = 0
    timer = setInterval(async () => {
      if (busy || run.status !== "pending") return
      if (Date.now() - started > this.limitMs) return finish({ status: "failed", error: "登录超时" })
      busy = true
      try {
        const got = await this.cookies(opened.browser)
        if (got.cookies.hatch_sess && !ESSENTIAL.every((n) => got.cookies[n]) && Date.now() - sentToChat > 20_000) {
          sentToChat = Date.now()
          run.step = "已登录，正在打开聊天页领取会话"
          await this.openChat(opened.port)
        }
        if (ESSENTIAL.every((n) => got.cookies[n])) {
          run.step = "正在向 muse.ai 确认会话"
          const renewed = await renewSession(this.site, got.cookies, got.exp, { fetchImpl: this.fetchImpl, wakeVm: false })
          // the window has done its part; onDone may still be checking the account answers
          close()
          if (run.stopped || run.status !== "pending") return
          run.step = "已领到会话，正在发一条测试消息确认账号能回答"
          try {
            const saved = await this.onDone(renewed.cookies, renewed.cookies_exp, renewed.label, renewed.vm)
            if (run.stopped || run.status !== "pending") return
            finish({ status: "done", handle: saved.handle, expires: saved.expires, label: saved.label })
          } catch (err) {
            finish({ status: "failed", error: err.message })
          }
        }
      } catch (err) {
        run.note = err.message
      } finally {
        busy = false
      }
    }, this.everyMs)
    return id
  }

  async cookies(browser) {
    const { cookies = [] } = await browser.send("Storage.getCookies", {})
    const out = { cookies: {}, exp: {} }
    for (const c of cookies) {
      const domain = String(c.domain || "").replace(/^\./, "")
      if (domain !== this.host && !this.host.endsWith(`.${domain}`)) continue
      out.cookies[c.name] = c.value
      if (c.expires > 0) out.exp[c.name] = Math.floor(c.expires)
    }
    return out
  }

  status(id) {
    const run = this.runs.get(id)
    if (!run) return null
    this.expire(run)
    const { status, step, note, handle, expires, label, error } = run
    return {
      status,
      ...(status === "pending" || status === "waiting" || status === "importing" ? { step, ...(note ? { note } : {}) } : {}),
      ...(handle ? { handle, expires, label } : {}),
      ...(error ? { error } : {}),
    }
  }
}
