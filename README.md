# AgentX

本地轻量 LLM 网关 + 桌面控制台：聚合自定义供应商，四协议互转（OpenAI Chat / OpenAI Responses / Anthropic Messages / Google Gemini），支持基础用量记账（含缓存 Token）与订阅账号桥接（Claude Code / Codex OAuth）。

形态只有桌面应用：Tauri 窗口 + 系统托盘，主进程内嵌本地网关（无独立 CLI，也不提供浏览器控制台）。技术栈：Rust（Tokio / axum / reqwest / serde）+ Tauri v2 + React 18 / TypeScript / Vite。

## 目录结构

```
AgentX/
├── Cargo.toml                  # Cargo workspace：members = ["crates/*", "src-tauri"]
├── rust-toolchain.toml
├── src-tauri/                  # Tauri v2 桌面壳（package: agentx-desktop）
│   ├── Cargo.toml  build.rs
│   ├── tauri.conf.json         # frontendDist → ../frontend/dist
│   ├── capabilities/  icons/
│   └── src/{main.rs, lib.rs}
├── crates/
│   ├── core/                   # agentx-core：IR、协议编解码、provider 选择
│   ├── config/                 # agentx-config：配置模型、读写、校验
│   ├── usage/                  # agentx-usage：JSONL 记账、查询
│   ├── sessions/               # agentx-sessions：本机 Codex / Claude / Qoder 会话文件扫描与用量汇总
│   ├── agents/                 # agentx-agents：主流 Agent 检测、配置接入、备份与恢复
│   ├── plugins/                # agentx-plugins：内置供应商插件宿主、模型目录与运行时管理
│   ├── auth/                   # agentx-auth：Claude/Codex OAuth、token 刷新、配额解析、加密凭据库
│   └── gateway/                # agentx-gateway：axum 本地网关库（协议端点 + 管理 API）
├── frontend/                   # React + Vite 桌面控制台界面
└── scripts/gen-icons.ps1       # 从 AgentX 标记生成 src-tauri/icons 图标
```

前端约定：组件样式使用 CSS Modules，图标统一使用 Lucide，颜色与字体取自 `frontend/src/styles/tokens.css`，入场动画复用全局 `.anim`。

目录使用短名，Cargo 包名统一 `agentx-*` 前缀（`crates/core` 的包名是 `agentx-core`，避免与 Rust 内置 `core` crate 重名）。

## 开发

```bash
# 首次安装依赖（根目录 @tauri-apps/cli + frontend 依赖）
pnpm install
pnpm --dir frontend install

# 开发模式：自动起 Vite(1420) + 编译并打开 AgentX 窗口（Tauri WebView 专用）
pnpm desktop dev

# 仅构建前端资源
pnpm build

# 打包安装包/可执行文件（产物在 Cargo target 目录的 release/bundle/）
pnpm desktop build
```

- 网关默认监听 `http://127.0.0.1:3426`；Tauri 主进程内嵌启动，端口已被占用时复用已有实例。
- 客户端调用 `/v1/*` 与 `/v1beta/*` 需携带网关 API Key（支持 `Authorization: Bearer`、`x-api-key`、`x-goog-api-key`，Gemini 也支持 `?key=`）；首次启动自动生成并写入 `config.json` 的 `gateway.apiKey`，可在网关页复制或重新生成，重新生成后需点击「保存配置」才会生效，保存后旧密钥立即失效。
- 关闭主窗口默认隐藏到系统托盘，网关继续运行；可在设置页切换为「退出 AgentX」，也可设置启动时最小化到托盘。托盘左键显示窗口，右键菜单可显示主窗口或退出。
- 设置页包含：外观（主题、界面缩放 90%–125%、减少动效）；启动与托盘（关闭窗口行为、启动时窗口状态）；数据与隐私（按 Agent 控制会话读取来源、清空用量记录）；网络（出站代理：跟随系统 / 手动 HTTP、HTTPS 或 SOCKS5 / 不使用，重启后生效）；通知与提示（顶部消息提示停留时长、错误提示常驻）；关于与维护（配置备份导出与导入、版本、打开配置/数据目录、复制诊断信息）。桌面偏好保存在 `config.json` 的 `preferences` 中；配置备份包含 `config.json`（含 API Key）与加密凭据，导入后需重启 AgentX 生效。
- 本机客户端接入地址：`http://127.0.0.1:3426/v1`（面板「网关」页显示当前运行地址、四协议接入示例、可用模型与网关配置）。

## 当前进度

- M0 完成：配置模型与原子写入（`agentx-config`）、管理 API 与 `/api/health`、provider CRUD（接口脱敏返回 key 池预览）。
- M1（OpenAI 通路）完成：`/v1/chat/completions` 非流式与 SSE 流式、模型名映射与回复模型名回写、`/v1/models` 与 JSONL 用量记账。
- M2（四协议互转）完成：统一 IR 与 `codec/{openai_chat,responses,anthropic,gemini}`，支持四种入站协议与四种上游协议任意交叉转换（非流式与 SSE 流式）：
  - 入站：`/v1/chat/completions`、`/v1/responses`、`/v1/messages`（含 `/v1/messages/count_tokens` 估算）、`/v1beta/models/{model}:generateContent`（及 `:streamGenerateContent`，支持 `alt=sse` SSE 与默认 JSON 数组流）。
  - 四种协议的同协议请求均走无损透传快速路径（仅重写模型名，保留 thinking / cache_control / reasoning / previous_response_id / thoughtSignature 等原生字段）；跨协议经 IR 转换，错误按客户端入站协议格式封装。
- 桌面与前端：React 面板只运行在 Tauri WebView 中，通过 `invoke('gateway_base_url')` 访问内嵌网关；系统托盘常驻；界面上支持系统/浅色/深色主题，全部中文界面与 Lucide 图标。
- 供应商高级能力：多密钥池（按请求轮询；401/403/408/409/425/429/5xx 或网络错误自动切换下一个密钥）、自定义请求头（同名覆盖默认鉴权头）、额外请求体 Extra body（顶层合并，`!key` 强制覆盖，禁止 model/messages 等受控字段）、四协议自动检测（`POST /api/providers/detect`）与模型探测（`/models`、`/test`）。旧配置单 `apiKey` 自动兼容并迁移为 `apiKeys` 数组。
- Cache token 记账：四协议与流式均归一解析缓存读/写 token（`prompt_tokens` 为含缓存的总输入），写入 `usage.jsonl`（旧记录缺字段按 0 兼容），`/api/usage` 汇总返回 `cacheReadTokens` / `cacheWriteTokens`。用量页参考 magpie 重做：顶部 KPI 仪表区采用不对称 Bento 布局（大号 Token 消耗主卡展示完整数值与 Token 构成，四张指标卡分别展示请求与成功率、缓存命中率、平均延迟与输出速度及趋势火花线），可切换 Token / 请求 / 缓存命中率的用量趋势折线图（悬浮查看分时明细与区间概览），最近 53 周每日用量热力图（Token / 请求切换），以及供应商明细列表（请求与成功率、总 Token 与占比、缓存命中、平均耗时、输出速度）。支持 24 小时 / 7 天 / 30 天 / 全部时间范围，按本地时区聚合。
- 订阅账号桥接（P1，已实现）：供应商认证方式可选 API Key / 订阅账号；支持 Claude Code（PKCE 授权码 + 粘贴 `code#state` 或回调 URL）与 Codex（设备码后台轮询）登录；access token 临近过期自动刷新，401 时强制刷新并重试一次；同一供应商可登录多个账号，按请求轮询并在失败/限流/凭据失效时切换；账号支持启停、重新登录、删除、状态检测与配额/余额刷新展示；凭据用 AES-256-GCM 加密保存在配置目录的 `credentials.enc`（密钥 `credentials.key`），配置与管理 API 只保存脱敏账号元数据。真实账号 OAuth 尚需在桌面端用个人账号实测（流程由本地 mock OAuth 集成测试覆盖）。
- 供应商页布局：顶部为紧凑供应商列表（参考 magpie 的行式列表），下方为「订阅账号 OAuth 登录」区域，提供 Claude Code / Codex 两个 OAuth 登录选择；点击 OAuth 登录不弹窗，当前卡片展开并占满整行，授权登录面板直接显示在该卡片内部（授权链接/设备码、复制链接、重新打开、Claude 授权码粘贴与取消），Codex 等其他订阅卡片自动换到下一行；取消不会添加任何供应商，只有授权成功后才复用已存在的同类型订阅供应商或自动创建默认订阅供应商并绑定账号。已登录账号、配额面板也在页面下方直接展示和管理。
- 网关页（参考 magpie）：顶部状态卡展示运行状态、当前客户端接入地址与统计，不再重复展示「本地网关」标题；「连接客户端」支持 OpenAI Chat / Responses / Anthropic / Gemini 四协议切换，实时生成 curl / Python / Node 示例并按所选模型与真实 API Key 更新；「可用模型」汇总已启用供应商的模型与映射别名，支持搜索、点击设为示例模型与复制 ID；「网关配置」可修改监听地址（仅本地回环）、监听端口（1024–65535）与请求超时（5–3600 秒），并展示 API Key，支持复制与重新生成（新密钥生成后先标记为待保存，点击「保存配置」后生效并使旧密钥失效），保存写入 `config.json`，端口/地址修改会在界面提示需重启 AgentX 生效，超时立即生效。
- 智能体接入（Agents）：支持 Claude Code、Codex、Gemini CLI、Pi、Qoder、ZCode、WorkBuddy 七类主流 Agent；页面顶部展示本机检测与接入统计及「重新检测」；已检测 Agent 使用可展开/收起的卡片：头部展示 Agent 信息与接入开关（开启即接入、关闭即恢复原始配置），折叠态在标题与开关之间显示当前模型胶囊，点击卡片标题区域展开或收起配置；展开后隐藏标题旁的模型胶囊并显示当前模型、当前地址、配置文件列表、AgentX 模型选择器与「恢复原配置」按钮；已接入时切换模型立即写入并保留首次备份。未检测到的 Agent 收在下方「安装其他 Agent」区域，按平台给出 PowerShell / npm 安装命令或桌面应用官网地址并支持一键复制。接入前自动备份原始配置到配置目录的 `agent-backups/`（JSON / TOML 保留原字段与顺序，TOML 保留注释，`.env` 保留注释与其他变量）；CLI / 桌面 Agent 配置改写为本地网关地址与 AgentX API Key，新会话或重启对应 Agent 后生效。接入适配：Codex 生成 AgentX 模型目录 `~/.codex/agentx-models.json` 并通过 `config.toml` 的 `model_catalog_json` 引用（目录与配置一起备份/恢复并显示）；Pi 写入 `~/.pi/agent/models.json` 与 `settings.json`；Qoder 自动适配 `~/.qoder` / `~/.qoder-cn` 的 `settings.json`；ZCode 同时写入 `~/.zcode/v2/config.json` 与 `provider_config.json`；WorkBuddy 自动适配 `~/.workbuddy` / `~/.workbuddy-ai` 的 `models.json` 并保留其他模型。不做 Agent 版本管理、Profiles、资源库 / MCP / Skills。
- 协议增强（P2 已实现子集）：
  - **多模态图片映射**：四协议之间双向映射 Base64 图片与 URL 图片（OpenAI Chat `image_url`、Responses `input_image`、Anthropic `image.source`、Gemini `inlineData` / `fileData`），保留 OpenAI/Responses 的 `detail`。
  - **推理字段基础映射**：统一 `effort` / `budgetTokens` / `summary` / `includeThoughts`，在 OpenAI Chat `reasoning_effort`、Responses `reasoning`、Anthropic `thinking`、Gemini `thinkingConfig` 之间转换；Responses 流式 reasoning summary 增量映射为 ThinkingDelta。
  - **缓存控制映射**：同协议保留原生 `cache_control` / `prompt_cache_key`；Anthropic `cache_control` 跨协议转发到 Responses 或官方 OpenAI Chat 时按会话键注入 `prompt_cache_key`；OpenAI `prompt_cache_key` 转到 Anthropic 时自动添加 system 与末条消息的 `cache_control: ephemeral` 断点。
  - **会话亲和**：按 `prompt_cache_key`、会话 ID、`previous_response_id` 或对话起始指纹生成会话键，在同一供应商的 API Key 池或订阅账号池内保持粘性（30 分钟 TTL、最多 4096 条），凭证失败/失效时自动遗忘并回退轮询。
- 会话页（参考 magpie）：侧栏「运行」分组新增「会话」；读取本机已有的 Codex rollout（`~/.codex/sessions`、`archived_sessions`）与 Claude Code / Qoder / Qoder CN 项目会话（`~/.claude`、`~/.qoder`、`~/.qoder-cn` 的 `projects/*/*.jsonl`），按 Agent 分组展示会话 ID、更新时间、模型链、工作目录、Token 消耗（输入 / 输出 / 缓存）与调用次数；支持按 Agent 标签筛选、关键词搜索、手动刷新，点击会话展开查看元数据与最近 60 条文本消息。只读本地文件，不上传、不保存对话副本。后端按文件大小与修改时间缓存解析结果，前端切页复用会话列表、筛选、折叠与已展开详情，并每 15 秒静默检查文件变化。
- 插件页（参考 magpie）：侧栏「系统」分组「插件」用于安装与管理 Magpie 社区「供应商接入」插件（OpenCode provider/auth 插件包，如 WorkBuddy、ZCode 等）。发现页同步 registry.json，只展示供应商接入类插件（含使用人数、点赞数、搜索、只看未安装与按热度排序），可一键安装；底部也支持通过 npm 包名、GitHub 仓库或本地插件目录安装。已安装插件支持启停、JSON 选项编辑与卸载，记录保存在配置目录的 `plugins.json`，npm / GitHub 包安装在 `plugins/packages/`。插件在 Node 22 宿主中运行（优先复用系统 node，缺失时自动下载校验过的固定版本 Node）；登录、账号管理、模型发现与退出在「供应商」页完成，未登录不展示模型，登录后模型进入顶部供应商列表并通过网关反代。网关中间件、Agent 集成、页面扩展、工具扩展插件不再支持。
- 不提供：独立 CLI、浏览器控制台、开机自启、匿名遥测、重型插件宿主（Magpie 网关中间件运行时、内置插件运行时、页面/工具/Agent 集成插件）等重能力。
