# AgentX 技术开发方案

> 本文档定义 AgentX（magpie 轻量版）的定位、范围、架构、技术栈与验收标准。
> 参考对象：magpie（`E:\Projects\magpie`），AgentX 取其网关内核思路，去掉重资产子系统。

## 1. 项目定位

AgentX 是一个**本地轻量 LLM 网关**：在本机起一个统一入口，聚合多个自定义供应商（API Key 或订阅账号），在四种主流协议之间互转，支持基础用量记账，并附带一个桌面面板。

- **一句话闭环**：客户端 → AgentX 本地网关 → 选定上游 → 流式返回 → 记一笔用量。
- **目标平台**：macOS / Windows / Linux；只提供桌面版（Tauri + React 桌面控制台 + 系统托盘），本地网关由桌面主进程内嵌，不单独提供 CLI 或浏览器控制台。
- **非目标**：独立 CLI、浏览器控制台、开机自启、匿名遥测、插件宿主、Library/Skills/MCP 复用、隐私 NER 模型、Artifacts、远程共享、同步备份、复杂路由策略。

## 2. 范围划分

### 2.1 P0（本期）

| 能力 | 范围 |
| --- | --- |
| 协议入口 | OpenAI Chat Completions、OpenAI Responses、Anthropic Messages、Google Gemini 四种入站 |
| 协议出站 | 按供应商声明的协议类型转出（OpenAI / Responses / Anthropic / Gemini） |
| 供应商配置 | 名称、协议、base URL、API Key、模型列表、模型名映射 |
| 转发 | 头/体透传、SSE 流式透传、上游错误原样透传（不跨供应商兜底） |
| 记账 | 模型、上游、token（prompt/completion/cache read/cache write）、时间、状态，JSONL 落盘 |
| 接口 | 本地管理 API + React 桌面面板（无独立 CLI） |
| 桌面 | Tauri v2 窗口 + 系统托盘，React 面板调本地 API |

### 2.2 P1（已实现）

- 订阅账号桥接：Claude Code（PKCE 授权码粘贴）与 Codex（设备码）OAuth 登录态、token 自动刷新、AES-256-GCM 加密凭据存储、同一供应商下多账号管理与轮换/故障切换。
- 账号状态检测（active / needsReauth / rateLimited / error）与账号级配额/余额读取展示。
- 桌面面板：供应商页改为顶部紧凑列表（参考 magpie）+ 下方「订阅账号 OAuth 登录」区域；供应商弹窗内配置认证方式与订阅类型。点击 OAuth 登录后不弹窗：当前订阅卡片展开并占满整行，授权登录面板直接显示在该卡片内部（授权链接/设备码、复制与重新打开、Claude 授权码粘贴、取消与有效期），其余订阅卡片（如 Codex）自动换到下一行；取消不产生任何配置，只有 OAuth 授权成功后才复用已有同类型供应商，或自动创建默认订阅供应商并添加账号。

### 2.3 P2（按需触发，部分已实现）

已实现（协议增强与轻量会话亲和）：
- **图片内容块映射**：统一 `ImageBlock`（Base64 / URL），四协议双向映射（OpenAI Chat `image_url`、Responses `input_image`、Anthropic `image.source`、Gemini `inlineData` / `fileData`），保留 OpenAI/Responses 的 `detail`。
- **四协议同协议原生透传**：入站与上游协议一致时原样转发请求体（仅重写模型名），保留 Anthropic `thinking` / `cache_control`、Responses `reasoning` / `include` / `previous_response_id`、Gemini `thoughtSignature` 等原生字段；非流式与流式均支持，用量照常归一记账。
- **推理字段基础透传**：IR 归一 `ReasoningConfig`（effort / budgetTokens / summary / includeThoughts），四协议请求参数互相映射；Responses 流式 reasoning summary 增量映射为 ThinkingDelta。
- **缓存控制映射**：同协议原样保留原生缓存指令；Anthropic 请求显式 `cache_control` 跨协议转发到 Responses（或官方 OpenAI Chat）时，按稳定会话键注入 `prompt_cache_key`；反向从 OpenAI 请求携带 `prompt_cache_key` 转到 Anthropic 时，自动在 system 与最后消息块放置 `cache_control: ephemeral` 断点。
- **会话亲和**：按 `prompt_cache_key` / 会话 ID / `previous_response_id` / 对话起始指纹生成会话键，在同一供应商的 API Key 池或订阅账号池内保持粘性；绑定 30 分钟 TTL、最多 4096 条、凭证失败或失效时自动遗忘并回退轮询。

仍未做（按需再评估）：文档/音频多模态、跨协议回放加密推理状态、Gemini 显式 `cachedContent` 资源管理、意图路由、SQLite 存储、Web 面板增强、同步备份、远程共享。

## 3. 总体架构

### 3.1 分层与进程形态

```
┌─────────────────────────────────────────────────────────┐
│  桌面壳 Tauri v2（Rust 主进程）                           │
│  ├─ 系统托盘 / 窗口 / 生命周期（关闭窗口隐藏到托盘）      │
│  └─ React WebView ──┐                                     │
└────────────────────┼─────────────────────────────────────┘
                       │ 127.0.0.1 本地 HTTP（管理 API）
┌──────────────────────▼─────────────────────────────────────┐
│  agentx-gateway  axum 服务（桌面主进程内嵌）                  │
│  ├─ 协议端点（对外给客户端）  /v1/chat/completions 等      │
│  ├─ 管理 API（给桌面面板）  /api/providers 等             │
│  └─ 中间件：CORS（仅桌面 WebView 来源）、超时、日志         │
├────────────────────────────────────────────────────────────┤
│  agentx-core  网关内核（不依赖 axum / Tauri）                │
│  ├─ IR 中间表示（消息 / 工具 / 流式事件 / 用量）           │
│  ├─ 协议 decoder：四家入站 → IR                            │
│  ├─ 协议 encoder：IR → 四家出站 + 流式事件回填             │
│  ├─ provider 选择、模型映射                               │
│  └─ 协议鉴权头生成（API Key 路径）                         │
├────────────────────────────────────────────────────────────┤
│  agentx-config 配置读写   agentx-usage 记账   agentx-auth OAuth/凭据库   agentx-agents 本地 Agent 配置适配 │
└────────────────────────────────────────────────────────────┘
```

- **core 与壳解耦**：`agentx-core` 是纯 Rust 库，不引 Web 框架和桌面壳；网关库与 Tauri 共用。
- **单一运行形态**：桌面主进程内嵌启动网关；端口已被占用时复用已有实例，不再提供独立服务命令。

### 3.2 协议转换原则

采用**中间表示（IR）**，不做 4×4 直连转换：

```
入站 decoder（协议 body → IR）→ IR → 出站 encoder（IR → 上游请求 / 流式事件）
```

- 新增协议只加一对 decoder/encoder，不影响其他组合。
- IR 覆盖：system 文本、user/assistant 文本、图片块（Base64/URL）、工具定义、工具结果回填、tool call、推理配置与 thinking 块、缓存提示、usage、finish 原因。
- 同协议请求走原生透传（仅重写模型名），保留 IR 未建模的协议字段；跨协议经 IR 转换。
- 字段缺失按"未知"处理，不猜成空值或默认值。

## 4. 技术栈定稿

### 4.1 后端（Rust）

| 类别 | 选型 | 备注 |
| --- | --- | --- |
| 语言 | Rust stable（edition 2021） | 本机 cargo/rustc 1.101.0 已就绪 |
| 异步运行时 | Tokio | axum 生态默认 |
| Web 框架 | axum 0.8 | 类型化路由、Tower 中间件、SSE/流式 |
| HTTP 客户端 | reqwest（rustls-tls） | 上游转发，流式 body |
| 序列化 | serde / serde_json | 配置与消息体 |
| 错误处理 | thiserror（库）+ anyhow（网关库内部错误） | 分层错误类型 |
| 日志/观测 | tracing | 结构化日志，P2 再接导出（不引 tracing-subscriber） |
| 中间件 | tower-http | CORS、超时、限流、日志 |
| 字节/流 | bytes / futures-util / hyper-util | 流式分片与背压 |
| 配置格式 | JSON（起步） | 存 `~/.config/agentx/config.json`，不引配置框架 |
| 用量存储 | JSONL 追加写 | `~/.local/share/agentx/usage.jsonl`；P2 再换 SQLite |
| 测试 | cargo test | 真实 fixture 回放，禁止连真实厂商 |

### 4.2 桌面与前端

| 类别 | 选型 | 备注 |
| --- | --- | --- |
| 桌面壳 | Tauri v2 | Rust 后端内嵌 core，WebView 面板，托盘 + 窗口 |
| 前端框架 | React 18 + TypeScript | 面板界面 |
| 构建工具 | Vite 5 + pnpm | 本机 Node 22.23、pnpm 12.31 已就绪 |
| 状态/请求 | 轻量自研 fetch 封装（必要时再加 Zustand） | 不引入重型前端框架 |
| 桌面打包 | tauri build | 出 macOS/Windows/Linux 安装包 |

### 4.3 关键第三方依赖（版本以 Cargo.toml 锁定为准）

`axum` `tokio` `reqwest` `serde` `serde_json` `thiserror` `anyhow` `tracing` `tower-http` `bytes` `futures-util` `hyper-util` `ring` `base64` `sha2` `url` `time` `toml_edit` `tauri`（启用 `tray-icon`）。

## 5. 仓库结构（Cargo Workspace）

```
AgentX/
├── Cargo.toml                  # Cargo workspace：members = ["crates/*", "src-tauri"]，共享 workspace.dependencies
├── rust-toolchain.toml         # stable + rustfmt + clippy
├── .gitignore  README.md  LICENSE
├── src-tauri/                  # Tauri v2 桌面壳（package: agentx-desktop）
│   ├── Cargo.toml  build.rs
│   ├── tauri.conf.json         # frontendDist → ../frontend/dist，beforeDevCommand → pnpm --dir frontend dev
│   ├── capabilities/default.json
│   ├── icons/                  # 应用图标（由 Logo C 导出）
│   └── src/{main.rs, lib.rs}
├── crates/
│   ├── core/                   # package: agentx-core — 网关内核：IR、decoder/encoder、provider 选择
│   ├── gateway/                # package: agentx-gateway — axum 网关库、协议端点、管理 API
│   ├── config/                 # package: agentx-config — 配置模型、读写、校验、默认值
│   ├── auth/                   # package: agentx-auth — OAuth（Claude/Codex）、token 刷新、配额解析、加密凭据库
│   ├── agents/                 # package: agentx-agents — Claude Code / Codex / Gemini CLI / Pi / Qoder / ZCode / WorkBuddy 配置检测、改写与备份恢复
│   └── usage/                  # package: agentx-usage — JSONL 记账、查询
├── frontend/                   # React + Vite 面板
│   ├── package.json
│   ├── src/
│   └── dist/                   # 构建产物，Tauri 引用
├── scripts/gen-icons.ps1       # 从 Logo C 生成 src-tauri/icons 图标
├── fixtures/                   # 各协议真实请求/响应样本（测试回放用）
└── docs/
    ├── TECH_DESIGN.md          # 本方案
    └── design/agentx-console.html # UI 原型
```

- 目录名用短名，Cargo 包名统一 `agentx-*` 前缀（`crates/core` 的包名是 `agentx-core`，避免与 Rust 内置 `core` crate 重名）。
- 桌面壳按 Tauri v2 约定使用与前端并级的 `src-tauri/`，`tauri dev` 无需额外配置即可找到 `tauri.conf.json`。
- P0 初期可先单 crate 跑通，再按上述边界拆分为独立 crate。
- `agentx-core` 不得依赖 axum、Tauri、frontend。

## 6. 核心设计

### 6.1 供应商配置（示例）

```jsonc
{
  "providers": [
    {
      "id": "deepseek",
      "name": "DeepSeek",
      "protocol": "openai",            // openai | responses | anthropic | gemini
      "baseUrl": "https://api.deepseek.com/v1",
      "authMode": "apiKey",            // apiKey | subscription
      "subscriptionKind": null,        // claudeCode | codex，订阅模式必填
      "apiKeys": ["sk-...", "sk-..."],  // 多密钥池；旧配置单个 apiKey 自动兼容
      "accounts": [],                  // 订阅账号元数据；token 不落在这里
      "headers": { "X-Trace": "on" },  // 自定义请求头，可覆盖默认鉴权头
      "extraBody": { "service_tier": "flex" }, // 合并到上游请求体顶层；!key 强制覆盖
      "models": ["deepseek-chat", "deepseek-reasoner"],
      "modelMap": { "gpt-4o": "deepseek-chat" }
    }
  ],
  "gateway": { "bind": "127.0.0.1", "port": 3426 }
}
```

- 入站协议由监听路径判定；出站协议由 provider 的 `protocol` 字段决定 encoder。
- 模型名映射在出站前完成；回复中保留客户端原始请求的模型名。
- 每次转发在同供应商密钥池内轮询起点；遇到 401/403/408/409/425/429/5xx 或网络错误切换下一个密钥，400 等请求级错误立即返回。

### 6.2 协议端点规划

**对外协议端点（给客户端）**

| 路径 | 协议 |
| --- | --- |
| `POST /v1/chat/completions` | OpenAI Chat Completions |
| `POST /v1/responses` | OpenAI Responses |
| `POST /v1/messages`（`/v1/messages/count_tokens`） | Anthropic Messages |
| `POST /v1beta/models/{model}:generateContent`（`:streamGenerateContent`） | Google Gemini |
| `GET /v1/models` | 合并后的模型目录 |

**本地管理 API（给桌面面板）**

| 路径 | 用途 |
| --- | --- |
| `GET /api/health` | 健康检查、版本、监听地址 |
| `GET/POST/PUT/DELETE /api/providers` | 供应商 CRUD（`apiKeys` / `headers` / `extraBody`） |
| `POST /api/providers/models` | 探测上游模型列表（支持自定义头与草稿/已保存密钥） |
| `POST /api/providers/test` | 最小生成请求测试模型连通性 |
| `POST /api/providers/detect` | 四协议自动检测（先模型目录，必要时探测生成接口） |
| `POST/GET /api/providers/{id}/accounts/login[/{sessionId}]` | 发起/查询订阅账号登录（Claude 授权链接、Codex 设备码） |
| `POST/GET /api/subscription/login[/{sessionId}]` | 快捷登录：开始时不要求供应商；查询状态、提交 Claude 授权码（`.../complete`）或取消（`.../cancel`） |
| `POST .../accounts/login/{sessionId}/complete` / `.../cancel` | 提交 Claude 授权码完成登录 / 取消登录 |
| `PATCH .../accounts/{accountId}/enabled` | 启用或停用订阅账号 |
| `POST .../accounts/{accountId}/quota` | 刷新账号配额/余额并回写状态 |
| `DELETE .../accounts/{accountId}` | 删除账号并清理凭据库 |
| `GET /api/usage?range=...&tzOffsetMinutes=...` | 用量查询：范围汇总（请求 / 成功率 / Token / 缓存 / 平均耗时 / 各供应商明细）+ 趋势分桶 `timeline`（24 小时 24 个小时桶、7/30 天按日、全部按最早记录日起每日）+ 最近 53 周每日热力图 `heatmap`；`range` 支持 `24h`/`7d`/`30d`/`all`，按本地时区偏移对齐并补齐零值桶 |
| `GET /api/agents` | 列出全部支持 Agent 的检测结果、配置路径（Codex 含 `config.toml` 与 `agentx-models.json`；ZCode 含 `config.json` 与 `provider_config.json`）、当前模型/地址与接入状态 |
| `POST /api/agents/{id}/connect` | 备份原始配置并把 Agent 指向 AgentX 网关（写入网关地址、API Key 与 `{ model }`）；Codex 同时按当前已启用供应商的模型与映射别名生成 `~/.codex/agentx-models.json` 并设置 `model_catalog_json`；Pi / Qoder / ZCode / WorkBuddy 分别写入对应配置（Qoder 自动适配 `.qoder` / `.qoder-cn`，WorkBuddy 自动适配 `.workbuddy` / `.workbuddy-ai`）；`id` 支持 `claude-code`/`codex`/`gemini-cli`/`pi`/`qoder`/`zcode`/`workbuddy` |
| `POST /api/agents/{id}/model` | 在已备份的前提下切换已接入 Agent 的模型（Codex 同步重写模型目录；保留原备份用于恢复） |
| `POST /api/agents/{id}/disconnect` | 用原始配置备份恢复 Agent 配置，并移除备份文件 |
| `DELETE /api/usage` | 清空 `usage.jsonl` 中的全部历史用量记录，不影响配置、供应商和会话 |
| `GET /api/sessions` | 扫描本机 Codex rollout 与 Claude Code / Qoder / Qoder CN 会话文件，返回各 Agent 来源统计与会话列表（ID、模型链、工作目录、输入/输出/缓存 Token、调用次数、更新时间），只读不上传；受 `preferences.disabledSessionSources` 控制 |
| `GET /api/sessions/{agent}/{id}` | 读取指定会话的元数据与最近 60 条文本消息（自动过滤环境上下文与系统注入内容） |
| `GET /api/preferences` | 读取桌面偏好：关闭窗口行为（托盘/退出）、启动最小化、顶部提示停留时长、错误提示常驻、禁用会话来源、界面缩放（90/100/110/125）、减少动效（system/on/off）、出站代理模式（system/manual/off）与手动代理地址 |
| `PUT /api/preferences` | 更新桌面偏好并原子写入 `config.json`；顶部提示时长限制 1500–15000ms，会话来源仅接受 `codex`/`claude-code`/`qoder`/`qoder-cn`；手动代理校验 `http`/`https`/`socks5`/`socks5h` 地址，代理配置在下次启动时构建上游 HTTP 客户端生效 |
| `POST /api/backup/export` | 将当前配置（含 API Key）与凭据库文件 `credentials.enc`/`credentials.key`（base64）导出为 `agentx-backup` v1 JSON，写入数据目录 `backups/agentx-backup-<timestamp>.json` |
| `POST /api/backup/import` | 校验备份格式与配置后覆盖写入 `config.json` 及随附凭据库文件；返回 `restartRequired: true`，当前运行实例不热重载 |
| `GET /api/settings` | 当前监听配置、网关 API Key、运行时实际地址、配置路径、数据目录与是否需要重启生效 |
| `PUT /api/settings` | 修改监听地址（仅回环 IP）、监听端口（1024–65535）、请求超时（5–3600 秒）与网关 API Key（8–128 位字母、数字、`-`、`_`、`.`），校验后原子写入配置；API Key 保存后新密钥立即生效、旧密钥立即失效 |

> 管理 API 仅绑回环地址；远程访问与鉴权在 P2 处理。

### 6.3 流式模型

- IR 流式事件归一为三类：`TextDelta`、`ToolCallDelta{id, index, args_chunk}`、`Done{finish_reason, usage}`。
- tool call 参数按 id 拼接完整后再交出站 encoder；id 生成与长度限制按目标协议处理。
- 全程分片处理，**不在内存攒完整回复**；请求/响应体设上限。
- finish/stop 语义在 IR 层归一（完成 / 长度上限 / 工具调用 / 停止序列）。

### 6.4 认证与订阅账号桥接

- 供应商 `authMode` 支持 `apiKey` 与 `subscription`。订阅模式必须指定 `subscriptionKind`（`claudeCode` 或 `codex`），账号 `kind` 需保持一致；已有账号时禁止切换订阅类型。
- `agentx-auth` 独立承载 OAuth、刷新、配额解析与凭据库，不依赖 axum/Tauri：
  - **Claude Code**：本地生成 PKCE（S256）与 state，打开授权页后由用户粘贴 `code#state` 或完整回调 URL；用授权码兑换 access/refresh token，再读取 profile 获取邮箱与套餐。
  - **Codex**：请求设备码（`device_auth_id` / `user_code`），桌面端后台按间隔轮询；用户确认后换取授权码并兑换 token，从 `id_token` 解析邮箱、账号 ID 与套餐。
  - **刷新**：access token 距过期 5 分钟内自动刷新；每个账号有独立的异步锁，避免并发消耗 refresh token。
  - **凭据存储**：整个 token map 用 AES-256-GCM 加密写入配置目录 `credentials.enc`，密钥在 `credentials.key`（Unix 0600，原子写）。token 不进入 `config.json` 与管理 API 响应。
  - **转发**：按启用账号轮询起点；为上游注入订阅默认请求头（Claude `anthropic-beta: oauth-2025-04-20` / `Bearer`，Codex `originator: codex_cli_rs` / `chatgpt-account-id`），自定义请求头可覆盖；401 时强制刷新并重试一次，仍失败或 403/408/409/425/429/5xx/网络错误切下一个账号，400 直接返回；成功后回写账号状态。
  - **配额**：Claude 读取 `five_hour` / `seven_day` 等 utilization 与重置时间；Codex 读取主/次窗口、计划与 credits，结果保存到账号元数据并供面板展示。
- P0 的 API Key 注入路径保持不变，旧配置缺少 `authMode` 时默认按 `apiKey` 处理。

### 6.5 配置与目录

- 配置：`~/.config/agentx/config.json`（Windows：`%APPDATA%\agentx\config.json`）。
- 数据/日志：`~/.local/share/agentx/`（Windows：`%APPDATA%\agentx\`）。
- 订阅凭据：配置目录下的 `credentials.enc` 与 `credentials.key`（与配置文件同目录；测试使用临时目录隔离）。
- 首次启动生成默认配置；配置解析失败按"未知"处理并报错，不静默回退空值。
- 网关 API Key：`config.json` 的 `gateway.apiKey` 在首次加载（或旧配置缺少该字段）时自动生成（`agentx-<uuid>`）并写回配置；客户端推理入口 `/v1/*` 与 `/v1beta/*` 通过中间件校验密钥（支持 `Authorization: Bearer`、`x-api-key`、`x-goog-api-key` 与 Gemini `?key=` 查询参数），缺失或不匹配返回 401 且使用对应入站协议错误格式；管理 API `/api/*` 不走该鉴权。网关页「网关配置」展示 API Key，点击「重新生成」仅在本地生成草稿并标记待保存，点击「保存配置」后才提交生效并让旧密钥失效；保存前连接示例与当前生效密钥保持不变。
- 管理 API `PUT /api/settings` 会校验并持久化监听地址（仅允许 `127.0.0.1` / `::1` 等回环 IP）、端口（1024–65535）与请求超时（5–3600 秒）。网关运行时记录实际绑定的地址（`runtimeBind` / `runtimePort`）；若保存的监听配置与运行地址不同，`GET/PUT /api/settings` 返回 `restartRequired: true`，面板提示重启 AgentX 生效；`requestTimeoutSecs` 每次请求实时读取配置，保存后立即生效。

### 6.6 多模态、推理、缓存控制与会话亲和（P2 已落地子集）

- **图片块**：IR 使用 `ImageBlock { source: Base64{media_type,data} | Url{url,media_type}, detail, cache_control }`；OpenAI Chat `image_url`、Responses `input_image`、Anthropic `image.source`（base64/url）、Gemini `inlineData` / `fileData` 双向映射。URL 图片交给目标协议原生 URL/文件引用能力，不在网关下载图片字节。
- **同协议原生透传**：入站协议 == 供应商协议时直接转发原始请求体，仅把 `model` 重写为映射后的上游模型（Gemini 模型在 URL 路径中）；流式逐行转发并按协议重写事件里的模型字段，用量通过 `StreamDecoder` 归一解析。IR 未建模的字段（Anthropic thinking 签名与 cache_control、Responses reasoning/include/previous_response_id、Gemini thoughtSignature 等）因此无损保留。
- **推理字段基础映射**：IR `ReasoningConfig { effort, budget_tokens, summary, include_thoughts }` 在 OpenAI Chat `reasoning_effort`、Responses `reasoning`、Anthropic `thinking`（按 effort/budget 推导 enabled budget，并提高 `max_tokens`、关闭不兼容的 temperature/top_p）、Gemini `thinkingConfig` 之间转换；Anthropic 解码同时识别 `thinking: adaptive` + `output_config.effort`。Responses 流式 reasoning summary 增量映射为 `ThinkingDelta`。
- **缓存控制映射**：Anthropic 解码检测 `cache_control` 并标记 `cache_control_requested`；转发到 Responses 或官方 OpenAI Chat 时，如果请求没有 `prompt_cache_key`，网关用稳定会话键注入；OpenAI 请求带 `prompt_cache_key` 转到 Anthropic 时，编码器在 system 与最后一条消息块放置 `cache_control: ephemeral` 断点。第三方 OpenAI 兼容端点不注入 `prompt_cache_key`，避免不支持的字段导致 400。
- **会话亲和**：`crates/gateway/src/affinity.rs` 维护内存表（30 分钟 TTL、最多 4096 条），会话键优先取 `prompt_cache_key` / `session_id` / `conversation_id` / `thread_id` / `conversation` / `metadata.session_id` / `previous_response_id`，否则取 system + 首条用户消息指纹。API Key 按密钥 SHA-256 指纹匹配，订阅账号按账号 ID 匹配；凭证不可用、限流或失败时主动遗忘绑定并回退轮询，成功的新凭证会覆盖绑定。重启后从轮询重新建立粘性。

## 7. 分期里程碑与现状

### M0 — 工程骨架（已完成）
- workspace 初始化、四个 crate + 桌面壳边界、config 读写、axum 健康检查。
- Tauri + React 窗口能起来，面板通过本地 API 拿到 `/api/health`。
- **验收**：`cargo build` 通过；桌面窗口打开并显示健康状态。

### M1 — OpenAI 通路（已完成）
- IR 文本消息 + function calling；入站 OpenAI Chat → IR → 出站 OpenAI。
- 非流式与 SSE 流式；单 provider；模型映射。
- **验收**：用 fixture 与本地 httptest 上游跑通一轮对话与工具调用；流式分片正确。

### M2 — 其余三协议（已完成）
- Anthropic、Gemini、Responses 的 decoder/encoder 补齐；入站/出站任意组合经 IR 互通；cache token 字段归一。
- **验收**：四协议 fixture 双向回放通过；finish 原因与 usage 映射正确。

### M3 — 记账与供应商能力（已完成）
- JSONL 记账与查询（含 cache read/write）、供应商多密钥池、请求头、Extra body、协议检测与模型探测。
- **验收**：用量记录可按上游/时间查询；密钥池/订阅账号池内自动切换，但不跨供应商兜底（供应商兜底功能已移除）。

### M4 — 桌面应用完善（已完成）
- React 桌面控制台：供应商列表/新增/编辑、智能体（Agents：Claude Code / Codex / Gemini CLI / Pi / Qoder / ZCode / WorkBuddy 检测与接入、模型选择、恢复原配置）、网关（状态、四协议接入示例、可用模型、网关配置）、用量（不对称 Bento KPI 仪表区、可切换指标的趋势折线图、53 周每日热力图、供应商明细列表）、设置；系统托盘常驻与关闭到托盘。
- **验收**：面板完成 provider 增改并即时生效；网关页可复制接入示例、查看模型并保存网关配置；托盘可显示/退出；无独立 CLI 或浏览器控制台。

### P1 — 订阅账号桥接（已实现）

- Claude Code / Codex OAuth 登录、token 自动刷新、加密凭据库、同供应商多账号轮换与故障切换、账号状态检测、配额/余额读取与桌面端账号管理面板。
- 自动化验证：`crates/gateway/tests/subscription.rs` 通过本地 mock OAuth/上游覆盖 Claude 登录与转发、Codex 设备码后台轮询与 401 刷新重试、快捷登录取消不产生供应商且成功后自动创建、账号轮换跳过失效账号、凭据不泄密与删除清理；`agentx-auth` 单元测试覆盖 vault、授权码解析、JWT 身份解析与配额解析。
- 待实测：真实 Claude/Codex 账号 OAuth 联调（可能受网络或账号设备码安全设置影响）。

### P2 — 协议增强与轻量会话亲和（已实现子集）

- 图片内容块四协议映射、推理字段基础映射、缓存控制映射、四协议同协议原生透传、凭据池会话亲和。
- 自动化验证：`crates/core/tests/codecs.rs` 覆盖四协议图片往返、推理/缓存参数映射与 Responses 推理流事件；`crates/gateway/tests/p2_features.rs` 覆盖 Anthropic/Responses 原生字段透传、Anthropic 流式 thinking 签名保留与模型重写、跨协议图片/推理/缓存映射、API Key 池会话粘性与故障切换后更新绑定。

## 8. 测试策略

- **单元测试**：IR 映射、模型名映射、供应商选择、配置校验。
- **协议回放测试**：`fixtures/` 存放各协议真实请求/响应样本，序列化/反序列化与转换断言；上游用 httptest 桩。
- **集成测试**：起本地 axum 服务 + 桩上游，跑通完整请求—流式—记账链路。
- **约束**：测试不访问真实网络；临时 HOME 沙箱；并发与流生命周期用 `-race` 思路检查（Rust 下关注任务泄漏与背压）。

## 9. 风险与权衡

| 风险 | 说明 | 缓解 |
| --- | --- | --- |
| 协议组合爆炸 | 四协议 × 全特性组合量大 | IR 隔离；同协议走原生透传；跨协议已覆盖文本、工具调用、图片与基础推理/缓存映射，文档/音频按需再补 |
| 流式与任务生命周期 | 背压、任务泄漏、连接中断 | 分片处理、明确取消传播、集成测试覆盖中断场景 |
| serde 模型工作量 | 四协议结构需手写 | 先 IR 后各家映射；fixture 驱动补字段 |
| Tauri 平台依赖 | Windows WebView2、Linux WebKitGTK、macOS WKWebView | 开发机提前验证各平台；P0 先保证 Windows，其余随打包验证 |
| 订阅 OAuth 契约变化 | 第三方授权端点、scope 或设备码策略可能调整，真实账号流程未完全实测 | OAuth 端点与 client_id 集中在 `agentx-auth` 的 `AuthEndpoints`/常量；mock 集成测试固定契约，真实账号登录失败时按上游错误定位 |
| Rust 编译/迭代慢 | 重构与原型速度低于 TS | 边界拆清，core 先行；面板迭代不阻塞内核 |
| 占用与性能 | Rust 网关空载约 10–30MB；桌面壳额外少量 WebView 开销 | core 可脱离壳独立运行；流式不整包缓冲 |

## 10. 已确认项

1. **默认网关端口**：`3426`（避开 magpie 默认 3425），仅监听回环地址。
2. **面板范围**：供应商管理 + 网关页（状态/接入示例/模型/配置）+ 用量查看（含缓存 Token）+ 外观设置。
3. **配置格式**：JSON。
4. **首平台**：Windows 为首要开发/验证平台，macOS/Linux 随打包阶段验证。
5. **运行形态**：仅桌面应用 + 内嵌本地网关，不提供独立 CLI 与浏览器控制台。

## 11. 环境前提（本机已就绪）

- Rust：cargo/rustc 1.101.0、rustup 1.29.4。
- Node：v22.23.2、npm 10.9.8、pnpm 12.31.0。
- Tauri v2 系统依赖：Windows 需 WebView2（一般系统自带）；打包前再核对。
