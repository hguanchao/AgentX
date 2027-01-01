// Enforces the src/ui + design token conventions described in frontend/src/ui/README.md.
// Feature code must consume @/ui instead of importing Radix directly, and styles must read
// the shared --ax-* tokens instead of hardcoding typography or radii.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const srcDir = join(root, 'frontend', 'src')
const uiDir = join(srcDir, 'ui')
const tokensFile = join(srcDir, 'styles', 'tokens.css')

const codeRules = [
  { pattern: /from\s+['"]@radix-ui\//, message: '直接引用了 @radix-ui，请改用 @/ui 封装的组件' },
  {
    pattern: /from\s+['"](?:@\/components\/|\.\.?\/components\/)(Toggle|Tabs|Toast|HelpTip)['"]/,
    message: '引用了已移除的旧组件路径，请改用 @/ui',
  },
  {
    pattern: /role=["'](?:tab|tablist)["']/,
    message: '手写了 Tab 控件，请改用 @/ui 的 Tabs',
  },
]

const cssRules = [
  {
    pattern: /font-size:\s*\d/,
    message: '硬编码了字号，请使用 var(--ax-font-size-*)',
  },
  {
    pattern: /border-radius:\s*(?:\d+(?:\.\d+)?px|50%)/,
    message: '硬编码了圆角，请使用 var(--ax-border-radius-*)',
  },
  {
    pattern: /var\(--(?:txt|txt-2|txt-3|acc|acc-2|amber|rose|on-acc|bg|panel|panel-2|modal-bg|backdrop|line|line-2|hover|hover-subtle)\)/,
    message: '使用了旧版非规范变量，请改用 --ax-* 语义 token',
  },
]

function collect(dir, extensions, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry)
    if (statSync(full).isDirectory()) {
      if (full === uiDir) continue
      collect(full, extensions, out)
    } else if (extensions.some((ext) => entry.endsWith(ext))) {
      out.push(full)
    }
  }
  return out
}

const violations = []
for (const file of collect(srcDir, ['.ts', '.tsx'])) {
  const content = readFileSync(file, 'utf8')
  for (const rule of codeRules) {
    if (rule.pattern.test(content)) {
      violations.push(`${relative(root, file).split(sep).join('/')}: ${rule.message}`)
    }
  }
}

for (const file of collect(srcDir, ['.css'])) {
  if (file === tokensFile) continue
  const content = readFileSync(file, 'utf8')
  for (const rule of cssRules) {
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
