// Enforces the src/ui conventions described in frontend/src/ui/README.md.
// Feature code must consume @/ui instead of importing Radix directly or reintroducing
// legacy one-off wrappers that the unified layer replaced.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const srcDir = join(root, 'frontend', 'src')
const uiDir = join(srcDir, 'ui')

const rules = [
  { pattern: /from\s+['"]@radix-ui\//, message: '直接引用了 @radix-ui，请改用 @/ui 封装的组件' },
  {
    pattern: /from\s+['"](?:@\/components\/|\.\.?\/components\/)(Toggle|Tabs|Toast|HelpTip)['"]/,
    message: '引用了已移除的旧组件路径，请改用 @/ui',
  },
]

function collect(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry)
    if (statSync(full).isDirectory()) {
      if (full === uiDir) continue
      collect(full, out)
    } else if (/\.(ts|tsx)$/.test(entry)) {
      out.push(full)
    }
  }
  return out
}

const violations = []
for (const file of collect(srcDir)) {
  const content = readFileSync(file, 'utf8')
  for (const rule of rules) {
    if (rule.pattern.test(content)) {
      violations.push(`${relative(root, file).split(sep).join('/')}: ${rule.message}`)
    }
  }
}

if (violations.length > 0) {
  console.error('UI 约定检查失败:\n' + violations.map((item) => `- ${item}`).join('\n'))
  process.exit(1)
}

console.log('UI 约定检查通过')
