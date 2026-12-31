// Node compatibility prelude for Magpie's provider host.
//
// The host and provider adapters are plain ES modules that use Node's
// built-in modules for everything except a handful of Bun globals. This
// preload gives those globals safe no-op/fallback implementations so the
// same host runs on Node without Bun.

import { inspect } from "node:util"

const unavailable = (name) => () => {
  throw new Error(`${name} is not available in the AgentX provider host`)
}

const shell = unavailable("Bun.$")
shell.ShellPromise = function ShellPromise() {}
shell.ShellPromise.prototype.cwd = unavailable("Bun.$.cwd")

globalThis.Bun = {
  version: process.version,
  inspect,
  gc() {},
  shrink() {},
  spawn: unavailable("Bun.spawn"),
  spawnSync: unavailable("Bun.spawnSync"),
  $: shell,
}
