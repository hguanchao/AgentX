# AgentX

本地轻量 LLM 网关 + 桌面控制台：聚合自定义 API 供应商与内置订阅供应商，支持四种协议互转（OpenAI Chat / OpenAI Responses / Anthropic Messages / Google Gemini），提供用量统计、会话浏览、智能体接入与出站安全防护。

形态只有桌面应用：Tauri v2 窗口 + 系统托盘，主进程内嵌本地网关（无独立 CLI，也不提供浏览器控制台）。技术栈：Rust（Tokio / axum / reqwest / serde）+ Tauri v2 + React 18 / TypeScript / Vite。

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

前端约定：组件样式使用 CSS Modules，图标统一使用 Lucide，颜色与字体取自 `frontend/src/styles/tokens.css`，入场动画复用全局 `.anim`。目录使用短名，Cargo 包名统一 `agentx-*` 前缀，`crates/core` 的包名为 `agentx-core`。

## 开发

```bash
# 首次安装依赖（根目录 @tauri-apps/cli + frontend 依赖）
pnpm install
pnpm --dir frontend install

# 开发模式：先清空 debug 产物再编译并打开 AgentX 窗口（热重载阶段保持增量编译）
pnpm desktop dev

# 仅构建前端资源（Vite 构建前自动清空 frontend/dist）
pnpm build

# 打包 release：先清空 release 产物再构建
pnpm desktop build

# 打包 debug：先清空 debug 产物再构建
pnpm desktop build --debug

# 清空全部构建产物（debug + release）
pnpm clean
```

- Rust/Tauri 构建产物位于项目根目录 `debug/` 与 `release/`，分别通过目录联接到 `target/debug`、`target/release`；每次执行 `pnpm desktop dev` 或 `pnpm desktop build` 会先清空对应目录再全量构建，避免旧产物残留。`cargo clean` 只会清理 `target/`，不会影响项目文件。

- 网关默认监听 `http://127.0.0.1:3426`，由 Tauri 主进程内嵌启动；端口已被占用时复用已有实例。
- 客户端调用 `/v1/*` 与 `/v1beta/*` 需携带网关 API Key（支持 `Authorization: Bearer`、`x-api-key`、`x-goog-api-key`，Gemini 也支持 `?key=`）。首次启动自动生成并写入 `config.json` 的 `gateway.apiKey`，在网关页可复制或重新生成，重新生成后需保存配置生效。
- 关闭主窗口默认隐藏到系统托盘，网关继续运行；可在设置页改为退出 AgentX 或设置启动时最小化到托盘。
- 配置与备份位于用户配置目录（`%APPDATA%\agentx`），包含 `config.json` 与加密凭据；设置页支持配置备份导出、导入与清空用量记录。

## 主要能力

- **协议与网关**：支持 OpenAI Chat、OpenAI Responses、Anthropic Messages、Google Gemini 进出站；同协议走无损透传快速路径，跨协议经统一 IR 转换。内置 `/v1/models`、多模态图片映射、推理强度字段映射、缓存控制映射与会话亲和。
- **自定义 API 供应商**：多密钥池按请求轮询并在失败/限流时切换；支持自定义请求头、额外请求体、四协议地址独立配置（新建时按首个 Base URL 自动推导）、协议检测、模型探测与并行测试、模型映射与上下文/输出/价格/输入类型/能力/推理强度等高级设置、客户端标识（透传或固定 User-Agent）、供应商拖拽排序与站点图标。
- **订阅供应商**：内置 WorkBuddy AI、WorkBuddy、QwenWork、QwenWork Intl、华为云码、商汤小浣熊、商汤日日新、ZCode、Muse；支持账号登录、多账号轮询、过期检测与重新登录、模型发现与选择、启停与拖拽排序。Muse 内置 muse.ai 网页引擎，在 AgentX 中点击登录并打开或复制授权链接后，通过弹出的 Chrome / Edge 窗口登录 muse.ai 账号（需本机安装 Chrome / Edge / Chromium 之一），支持多账号、用量卡片、对话与生图、生视频模型能力。模型统一以「供应商ID/模型ID」限定名暴露给客户端与智能体。
- **智能体接入**：支持 Claude Code、Codex、Gemini CLI、Pi、Qoder、ZCode、WorkBuddy 七类 Agent 的检测、接入、模型选择与配置恢复；接入前自动备份原始配置，并同步完整模型元数据与 AgentX 本地 MCP 服务配置。
- **会话页**：只读扫描本机 Codex / Claude Code / Qoder / Qoder CN 会话文件，展示清洗后的会话标题、模型链、Token 消耗与消息详情，支持按 Agent 筛选、搜索、分组折叠与手动刷新。
- **用量页**：展示 Token 消耗、请求数与成功率、缓存命中率、平均延迟与输出速度，支持 Token / 请求 / 缓存命中率趋势图、近 53 周热力图、按供应商汇总与请求列表；请求详情可排查请求头、请求体与响应结果。
- **网关页**：按协议生成 curl / Python / Node 接入示例，示例与 API Key 默认脱敏且可一键复制完整内容；可用模型按供应商分组折叠；可配置监听地址、端口、请求超时与网关 API Key。
- **设置页**：覆盖外观（主题、缩放、减少动效）、启动与托盘、数据与隐私、安全防护（密钥/个人信息脱敏、代码批量外发检测、自定义脱敏词与规则、白名单、不脱敏供应商）、模型能力（识图、生图、视频生成、语音转文字、文字转语音、联网搜索与 MCP 服务）、网络（系统/手动代理）、通知与提示、关于与维护。
- **模型能力**：在「设置 → 模型能力」统一配置图像、语音与联网搜索的默认模型和搜索源；支持标准 API：`POST /v1/images/generations`、`POST /v1/videos`、`GET /v1/videos/{id}`、`GET /v1/videos/{id}/content`、`POST /v1/audio/transcriptions`、`POST /v1/audio/speech`、`POST /v1/search` 以及 `GET /v1/media/*` 媒体文件访问。聊天代理会在文本模型收到图片且未声明支持图片输入时，自动调用识图模型生成描述并替换图片块，结果按图片内容缓存。生图、视频与语音适配 OpenAI/Responses 兼容协议的自定义供应商（模型可在高级设置中标记 `image_generation`、`video_generation`、`speech_to_text`、`text_to_speech` 等能力）；联网搜索支持模型自带搜索与 Tavily / Brave / Exa / SearXNG 搜索 API，并可按优先顺序回退。
- **MCP 服务**：提供无状态 Streamable HTTP JSON-RPC 端点，包含识图、生图/视频与联网搜索三类工具；接入 Agent 时自动写入并随配置更新，使用各 Agent 的派生网关 Key 鉴权，断开接入时随备份一并恢复。端点包括 `POST {gateway}/mcp/agentx/vision`（`analyze_image`）、`POST {gateway}/mcp/agentx/image`（`generate_image`、`generate_video`、`generation_result`）、`POST {gateway}/mcp/agentx/web-search`（`web_search`、`web_fetch`）。
- **不提供**：独立 CLI、浏览器控制台、开机自启、匿名遥测、插件市场管理页面。
