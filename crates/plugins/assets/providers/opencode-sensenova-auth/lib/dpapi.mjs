/**
 * DPAPI 密封：Windows 用户态加密（CryptProtectData / CryptUnprotectData）。
 *
 * Node 版实现：通过 Windows PowerShell 调用 .NET ProtectedData（CurrentUser
 * 范围），与 Magpie / Bun FFI 写入的 `dpapi:<base64>` 密文完全互通。只替换了
 * 密钥加解密的 FFI 调用，seal / unseal / isSealed 的行为与原插件一致。
 */

import { spawnSync } from 'node:child_process'

const PREFIX = 'dpapi:'
let testApi

/** Tests force a working or a failing DPAPI; call with null to restore. */
export function _setCryptoForTests(api) {
  testApi = api
}

const unsealCache = new Map()
const sealCache = new Map()

function callProtectedData(mode, input) {
  const script =
    "$ErrorActionPreference='Stop';" +
    'Add-Type -AssemblyName System.Security;' +
    '$raw=[Convert]::FromBase64String([Console]::In.ReadToEnd().Trim());' +
    `$out=[System.Security.Cryptography.ProtectedData]::${mode}($raw,$null,[System.Security.Cryptography.DataProtectionScope]::CurrentUser);` +
    '[Console]::Out.Write([Convert]::ToBase64String($out))'
  const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
    input: input.toString('base64'),
    encoding: 'utf8',
    windowsHide: true,
    maxBuffer: 32 * 1024 * 1024,
  })
  if (result.error) throw result.error
  if (result.status !== 0) {
    throw new Error((result.stderr || `${mode} 调用失败`).trim().slice(0, 240))
  }
  const output = (result.stdout || '').trim()
  if (!output) throw new Error(`${mode} 没有返回结果`)
  return Buffer.from(output, 'base64')
}

function crypt32() {
  if (testApi !== undefined) {
    if (testApi?.loadError) throw new Error(testApi.loadError)
    return Promise.resolve(testApi)
  }
  if (process.platform !== 'win32') return Promise.resolve(null)
  return Promise.resolve({
    protect(plain) {
      const buffer = Buffer.isBuffer(plain) ? plain : Buffer.from(String(plain), 'utf8')
      const key = buffer.toString('base64')
      const cached = sealCache.get(key)
      if (cached) return cached
      const out = callProtectedData('Protect', buffer)
      sealCache.set(key, out)
      return out
    },
    unprotect(sealed) {
      const buffer = Buffer.isBuffer(sealed) ? sealed : Buffer.from(sealed)
      const key = buffer.toString('base64')
      const cached = unsealCache.get(key)
      if (cached) return cached
      const out = callProtectedData('Unprotect', buffer)
      unsealCache.set(key, out)
      return out
    },
  })
}

/** 是否为 DPAPI 密封值。 */
export function isSealed(value) {
  return typeof value === 'string' && value.startsWith(PREFIX)
}

/** 密封一个字符串。空值原样返回。Windows 上不可用时回退明文并记录原因。 */
export async function seal(value, { log } = {}) {
  const text = typeof value === 'string' ? value : value == null ? '' : String(value)
  if (!text) return ''
  let api = null
  try {
    api = await crypt32()
  } catch (e) {
    log?.(
      'warn',
      `sensenova: DPAPI could not be loaded (${e?.message ?? e}); storing the credential in plaintext, as 0.1.x did`,
    )
    return text
  }
  if (!api) return text
  try {
    return PREFIX + api.protect(text).toString('base64')
  } catch (e) {
    log?.(
      'warn',
      `sensenova: DPAPI cannot seal in this Windows session (${e?.message ?? e}); ` +
        `storing the credential in plaintext, as 0.1.x did`,
    )
    return text
  }
}

/** 解开一个密封值。明文（无前缀）原样返回。 */
export async function unseal(value) {
  const text = typeof value === 'string' ? value : value == null ? '' : String(value)
  if (!text || !text.startsWith(PREFIX)) return text
  const api = await crypt32()
  if (!api) throw new Error('这是 Windows DPAPI 密封的凭据，但当前环境没有 DPAPI，无法解开')
  try {
    return api.unprotect(Buffer.from(text.slice(PREFIX.length), 'base64')).toString('utf8')
  } catch {
    throw new Error('凭据解密失败：DPAPI 密文不属于当前 Windows 用户（换机器/换用户后需要重新登录）')
  }
}
