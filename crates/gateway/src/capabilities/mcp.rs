//! Minimal stateless Streamable-HTTP MCP JSON-RPC server for AgentX tools.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::{media, search, vision, CapError};
use crate::AppState;

fn tools_for(kind: &str) -> Option<Vec<Value>> {
    match kind {
        "vision" => Some(vec![json!({
            "name": "analyze_image",
            "description": "使用 AgentX 配置的识图模型分析一张图片，支持本地文件路径、http(s) URL 或 data URL。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "image": { "type": "string", "description": "本地图片路径、http(s) URL 或 data URL" },
                    "prompt": { "type": "string", "description": "可选的补充识图要求" }
                },
                "required": ["image"]
            }
        })]),
        "image" => Some(vec![
            json!({
                "name": "generate_image",
                "description": "使用 AgentX 配置的生图模型生成图片。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string", "description": "图片描述提示词" },
                        "model": { "type": "string", "description": "可选，供应商ID/模型ID，不填使用默认生图模型" },
                        "size": { "type": "string", "description": "可选，例如 1024x1024" },
                        "n": { "type": "integer", "description": "生成数量，默认 1" }
                    },
                    "required": ["prompt"]
                }
            }),
            json!({
                "name": "generate_video",
                "description": "使用 AgentX 配置的视频模型创建视频生成任务，返回任务 ID。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string", "description": "视频描述提示词" },
                        "model": { "type": "string", "description": "可选，供应商ID/模型ID" },
                        "size": { "type": "string", "description": "可选，例如 1280x720" },
                        "seconds": { "type": "integer", "description": "可选，视频时长（秒）" }
                    },
                    "required": ["prompt"]
                }
            }),
            json!({
                "name": "generation_result",
                "description": "查询视频生成任务状态；完成后下载视频到本地并返回路径和访问地址。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "jobId": { "type": "string", "description": "generate_video 返回的任务 ID" },
                        "waitSeconds": { "type": "integer", "description": "可选，最多等待多少秒，默认 0" }
                    },
                    "required": ["jobId"]
                }
            }),
        ]),
        "web-search" => Some(vec![
            json!({
                "name": "web_search",
                "description": "使用 AgentX 配置的联网搜索来源搜索网页，返回标题、URL 与摘要。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "搜索关键词" },
                        "count": { "type": "integer", "description": "可选，结果条数 1-20" }
                    },
                    "required": ["query"]
                }
            }),
            json!({
                "name": "web_fetch",
                "description": "读取公网网页正文（仅 http/https，限制大小与超时，不允许内网地址）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "网页地址" }
                    },
                    "required": ["url"]
                }
            }),
        ]),
        _ => None,
    }
}

fn tool_ok(text: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": text.into() }],
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": message.into() }],
    })
}

async fn call_tool(
    state: &AppState,
    kind: &str,
    name: &str,
    args: &Value,
) -> Result<Value, CapError> {
    let cfg = state.config_snapshot().await;
    match (kind, name) {
        ("vision", "analyze_image") => {
            let text = vision::analyze_image_tool(state, &cfg, args).await?;
            Ok(tool_ok(text))
        }
        ("image", "generate_image") => {
            let content = media::mcp_generate_image(state, &cfg, args).await?;
            Ok(json!({ "content": content }))
        }
        ("image", "generate_video") => {
            let text = media::mcp_generate_video(state, &cfg, args).await?;
            Ok(tool_ok(text))
        }
        ("image", "generation_result") => media::mcp_generation_result(state, &cfg, args).await,
        ("web-search", "web_search") => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let count = args
                .get("count")
                .and_then(Value::as_u64)
                .map(|value| value.min(20) as u8);
            let result = search::web_search(state, &cfg, query, count).await?;
            let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
            Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": result,
            }))
        }
        ("web-search", "web_fetch") => {
            let url = args.get("url").and_then(Value::as_str).unwrap_or_default();
            let result = search::web_fetch(state, &cfg, url).await?;
            let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
            Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": result,
            }))
        }
        _ => Err(CapError::bad_request(format!("未知工具：{name}"))),
    }
}

fn rpc_result(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }))
    .into_response()
}

pub async fn handle_mcp(
    State(state): State<AppState>,
    Path(kind): Path<String>,
    Json(message): Json<Value>,
) -> Response {
    let kind = kind.trim().to_string();
    let Some(tools) = tools_for(&kind) else {
        return rpc_error(Value::Null, -32602, "unknown MCP endpoint");
    };
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let id = message.get("id").cloned();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    if method.starts_with("notifications/") || (id.is_none() && method != "initialize") {
        return StatusCode::ACCEPTED.into_response();
    }
    let id = id.unwrap_or(Value::Null);
    match method.as_str() {
        "initialize" => {
            let protocol_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            rpc_result(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": format!("agentx-{kind}"),
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": "AgentX 本地能力工具。"
                }),
            )
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({ "tools": tools })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !tools
                .iter()
                .any(|tool| tool.get("name").and_then(Value::as_str) == Some(name.as_str()))
            {
                return rpc_result(id, tool_err(format!("未知工具：{name}")));
            }
            match call_tool(&state, &kind, &name, &args).await {
                Ok(result) => rpc_result(id, result),
                Err(err) => rpc_result(id, tool_err(err.message)),
            }
        }
        _ => rpc_error(id, -32601, "method not found"),
    }
}
