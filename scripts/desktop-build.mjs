#!/usr/bin/env node
// Build wrapper: wipes the selected Cargo profile before every Tauri dev/build,
// like Maven's clean phase. Artifacts are exposed at <project>/debug and
// <project>/release through directory junctions to target/<profile>.
import { spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(fileURLToPath(new URL('..', import.meta.url)))
const targetRoot = path.join(root, 'target')
const profiles = ['debug', 'release']

function normalizeLinkTarget(value) {
  return path.resolve(value.replace(/^\\\\\?\\/, ''))
}

function ensureArtifactLink(profile) {
  const realDir = path.join(targetRoot, profile)
  const linkPath = path.join(root, profile)
  fs.mkdirSync(realDir, { recursive: true })

  let existing = null
  try {
    existing = fs.lstatSync(linkPath)
  } catch (err) {
    if (err.code !== 'ENOENT') throw err
  }

  if (existing) {
    if (!existing.isSymbolicLink()) {
      throw new Error(`${linkPath} 已存在且不是目录联接，请先移走该目录`)
    }
    if (normalizeLinkTarget(fs.readlinkSync(linkPath)) === realDir) return
    try {
      fs.unlinkSync(linkPath)
    } catch {
      fs.rmdirSync(linkPath)
    }
  }
  fs.symlinkSync(realDir, linkPath, 'junction')
}

function ensureAllLinks() {
  for (const profile of profiles) ensureArtifactLink(profile)
}

function cleanProfile(profile) {
  const realDir = path.join(targetRoot, profile)
  fs.mkdirSync(realDir, { recursive: true })
  try {
    for (const entry of fs.readdirSync(realDir)) {
      fs.rmSync(path.join(realDir, entry), {
        recursive: true,
        force: true,
        maxRetries: 5,
        retryDelay: 250,
      })
    }
  } catch (err) {
    throw new Error(
      `清空 ${profile} 构建目录失败（请先退出正在运行的 AgentX）：${err instanceof Error ? err.message : String(err)}`,
    )
  }
  ensureArtifactLink(profile)
  console.log(`已清空 ${profile} 构建目录：${path.join(root, profile)}`)
}

function clean(profile) {
  if (profile === 'all') {
    for (const item of profiles) cleanProfile(item)
    ensureAllLinks()
    return
  }
  if (!profiles.includes(profile)) {
    throw new Error(`未知构建类型：${profile}（可选 debug / release / all）`)
  }
  cleanProfile(profile)
  ensureAllLinks()
}

let builtProfile = null
let buildCommand = null

function runTauri(args) {
  const cli = path.join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js')
  if (!fs.existsSync(cli)) {
    throw new Error(`未找到 Tauri CLI：${cli}，请先执行 pnpm install`)
  }
  const child = spawn(process.execPath, [cli, ...args], {
    cwd: root,
    stdio: 'inherit',
    env: { ...process.env, CARGO_TARGET_DIR: targetRoot },
  })
  child.on('error', (err) => {
    console.error(`启动 Tauri CLI 失败：${err.message}`)
    process.exit(1)
  })
  child.on('exit', (code) => {
    if (code === 0 && buildCommand === 'build' && builtProfile) {
      const bundle = path.join(root, builtProfile, 'bundle')
      const output = fs.existsSync(bundle) ? bundle : path.join(root, builtProfile)
      console.log(`构建完成，产物目录：${output}`)
    }
    process.exit(code ?? 1)
  })
}

const [command, ...rest] = process.argv.slice(2)
try {
  if (command === 'clean') {
    clean(rest[0] ?? 'all')
  } else if (command === 'dev') {
    const profile = rest.includes('--release') ? 'release' : 'debug'
    clean(profile)
    builtProfile = profile
    buildCommand = 'dev'
    runTauri(['dev', ...rest])
  } else if (command === 'build') {
    const debug = rest.includes('--debug') || rest.includes('-d')
    const profile = debug ? 'debug' : 'release'
    clean(profile)
    builtProfile = profile
    buildCommand = 'build'
    runTauri(['build', ...rest])
  } else {
    ensureAllLinks()
    runTauri(command ? [command, ...rest] : rest)
  }
} catch (err) {
  console.error(`构建准备失败：${err instanceof Error ? err.message : String(err)}`)
  process.exit(1)
}
