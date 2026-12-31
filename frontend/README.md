# AgentX Frontend

React 18 + TypeScript + Vite 桌面控制台界面，只运行在 AgentX 的 Tauri WebView 中。

## 命令

```bash
pnpm install
pnpm build    # tsc --noEmit && vite build
```

开发时从仓库根目录执行 `pnpm desktop dev`（Vite 仅作为 Tauri 的本地开发资源服务，不提供浏览器独立访问模式，也没有 `/api` 代理）。

## 结构

```
├── src/
│   ├── api/client.ts            # Tauri 内嵌网关 API 客户端（invoke gateway_base_url）
│   ├── App.tsx / App.module.css # 壳层：状态拉取、轮询、乐观更新、错误回滚
│   ├── components/              # Sidebar / ProviderCard / ProviderDialog / SubscriptionAccounts / ThemeSwitch / CopyButton 等
│   ├── views/                   # ProvidersView / UsageView / SettingsView
│   ├── constants/               # 视图与协议元数据
│   ├── theme/                   # 系统 / 浅色 / 深色主题
│   ├── types/index.ts           # 领域类型
│   └── styles/                  # 设计令牌（字体、配色）与全局样式
└── ...                          # package.json / vite.config.ts / tsconfig.json
```

## 数据接入

- `src/api/client.ts` 请求内嵌网关管理接口（`/api/health`、`/api/providers`、供应商账号登录/配额/启停/删除接口、`/api/usage`、`/api/settings`）。
- 非 Tauri 环境会直接提示“AgentX 控制台仅支持桌面应用”；Tauri 内通过 `invoke('gateway_base_url')` 获取内嵌网关地址。
- 开关切换使用乐观更新，接口失败自动回滚；网关不可达时侧栏状态变琥珀色并每 15 秒自动重试。
- 用量页展示请求数、Token（输入/输出及缓存读/写）与按供应商统计。
- 供应商弹窗支持「API Key / 订阅账号」认证方式与订阅类型配置；账号登录与管理位于供应商页下方「订阅账号 OAuth 登录」区域：点击 Claude Code / Codex 的 OAuth 登录后，当前卡片展开并占满整行、登录面板显示在该卡片内部（不弹窗），其余订阅卡片换到下一行；取消不会创建任何内容，授权成功后才自动创建订阅供应商（或复用同类型供应商）并绑定账号；已登录账号支持配额进度条、状态徽章、启停、重新登录与删除。

## 约定

- 图标统一使用 Lucide（`lucide-react`），界面不使用表情符号。
- 颜色、字体取自 `styles/tokens.css` 的设计令牌，不在组件内硬编码色值（供应商强调色除外）。
- 组件样式用 CSS Modules，入场动画复用全局 `.anim`（fade-up）。