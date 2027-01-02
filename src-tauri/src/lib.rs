//! AgentX desktop shell built on Tauri v2.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentx_config::{default_config_path, default_data_dir, AppConfig, CloseBehavior};
use agentx_gateway::AppState;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::OnceCell;

/// Shared cell holding the base URL of the embedded (or already running)
/// local gateway once bound.
#[derive(Clone)]
struct GatewayEndpoint(Arc<OnceCell<String>>);

#[tauri::command]
async fn gateway_base_url(
    endpoint: tauri::State<'_, GatewayEndpoint>,
) -> Result<String, String> {
    if let Some(url) = endpoint.0.get() {
        return Ok(url.clone());
    }
    // The embedded gateway starts in a background task; wait briefly so the
    // first frontend requests do not hit the fallback port when a custom
    // gateway port is configured.
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if let Some(url) = endpoint.0.get() {
            return Ok(url.clone());
        }
    }
    Ok("http://127.0.0.1:3426".to_string())
}

fn load_preferences() -> agentx_config::PreferencesConfig {
    std::fs::read_to_string(default_config_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<AppConfig>(&raw).ok())
        .map(|config| config.preferences)
        .unwrap_or_default()
}

fn open_in_file_manager(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

#[tauri::command]
fn open_directory(kind: String) -> Result<(), String> {
    let path = match kind.as_str() {
        "config" => default_config_path()
            .parent()
            .map(PathBuf::from)
            .ok_or_else(|| "无法解析配置目录".to_string())?,
        "data" => default_data_dir(),
        _ => return Err(format!("未知目录类型：{kind}")),
    };
    std::fs::create_dir_all(&path).map_err(|err| format!("创建目录失败：{err}"))?;
    open_in_file_manager(&path).map_err(|err| format!("打开目录失败：{err}"))
}

fn validate_external_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    if trimmed.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err("链接格式无效".to_string());
    }
    Ok(trimmed.to_string())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(&url)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|err| format!("打开外部链接失败：{err}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url)
            .spawn()
            .map_err(|err| format!("打开外部链接失败：{err}"))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map_err(|err| format!("打开外部链接失败：{err}"))?;
    }
    Ok(())
}

fn validate_claim_url(url: &str) -> Result<tauri::Url, String> {
    let parsed = tauri::Url::parse(url.trim()).map_err(|err| format!("链接格式无效：{err}"))?;
    if parsed.scheme() != "https" {
        return Err("仅支持打开 https 链接".to_string());
    }
    let host = parsed.host_str().unwrap_or_default();
    let allowed = host == "xiaohuanxiong.com" || host.ends_with(".xiaohuanxiong.com");
    if !allowed {
        return Err("该链接不支持在应用内打开".to_string());
    }
    Ok(parsed)
}

/// Reads one account's stored sign-in from the provider plugin host's auth store.
fn read_provider_account_auth(
    provider: &str,
    account_key: &str,
) -> Result<serde_json::Value, String> {
    let path = default_config_path()
        .parent()
        .map(|dir| dir.join("plugins").join("provider-host").join("auth.json"))
        .ok_or_else(|| "无法解析插件登录信息路径".to_string())?;
    let raw = std::fs::read_to_string(&path).map_err(|err| format!("读取插件登录信息失败：{err}"))?;
    let all: serde_json::Value =
        serde_json::from_str(&raw).map_err(|err| format!("解析插件登录信息失败：{err}"))?;
    let account_key = account_key.trim();
    if !account_key.is_empty() {
        if let Some(entry) = all.get(account_key) {
            return Ok(entry.clone());
        }
    }
    let prefix = format!("{provider}#");
    all.as_object()
        .and_then(|map| {
            map.iter()
                .find(|(key, _)| key.as_str() == provider || key.starts_with(&prefix))
                .map(|(_, value)| value.clone())
        })
        .ok_or_else(|| "未找到该账号的插件登录信息，请重新登录".to_string())
}

fn js_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

/// Seeds the official Raccoon web app with the OAuth tokens AgentX already holds
/// so the embedded page runs its own (invisible) captcha and claim flow signed in.
fn provider_claim_init_script(entry: &serde_json::Value) -> String {
    let field = |names: &[&str]| -> String {
        names
            .iter()
            .find_map(|name| entry.get(*name).and_then(|value| value.as_str()))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or_default()
            .to_string()
    };
    let access = field(&["access"]);
    let refresh = field(&["refresh"]);
    let uid = field(&["uid", "accountId"]);
    let name = field(&["cardName", "name", "phone"]);
    format!(
        r#"
(() => {{
  try {{
    if (!/(^|\.)xiaohuanxiong\.com$/.test(location.hostname)) return;
    const tokens = {{
      raccoon_token: {access},
      xhx_token: {access},
      raccoon_refresh_token: {refresh},
      user_id: {uid},
      user_name: {name}
    }};
    for (const [key, value] of Object.entries(tokens)) {{
      if (!value) continue;
      try {{ localStorage.setItem(key, value); }} catch (_) {{}}
      try {{
        document.cookie = key + "=" + value + "; path=/; domain=.xiaohuanxiong.com; secure; samesite=lax";
      }} catch (_) {{}}
    }}
  }} catch (_) {{}}
}})();
"#,
        access = js_string(&access),
        refresh = js_string(&refresh),
        uid = js_string(&uid),
        name = js_string(&name),
    )
}

#[tauri::command]
fn open_provider_claim_window(
    app: AppHandle,
    provider: String,
    account_key: String,
    url: String,
    title: Option<String>,
) -> Result<(), String> {
    let provider = provider.trim();
    if provider != "raccoon" {
        return Err("该供应商暂不支持应用内领取页".to_string());
    }
    let target = validate_claim_url(&url)?;
    let entry = read_provider_account_auth(provider, &account_key)?;
    let access = entry.get("access").and_then(|value| value.as_str()).unwrap_or_default();
    if access.trim().is_empty() {
        return Err("账号缺少登录令牌，请重新登录".to_string());
    }
    let script = provider_claim_init_script(&entry);
    let label = format!(
        "provider-claim-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default()
    );
    let window = WebviewWindowBuilder::new(&app, &label, WebviewUrl::External(target))
        .title(title.unwrap_or_else(|| "领取每日积分".to_string()))
        .inner_size(1180.0, 820.0)
        .min_inner_size(900.0, 640.0)
        .center()
        .initialization_script(script)
        .on_navigation(|next| {
            next.scheme() == "https"
                && next.host_str().is_some_and(|host| {
                    host == "xiaohuanxiong.com" || host.ends_with(".xiaohuanxiong.com")
                })
        })
        .build()
        .map_err(|err| format!("打开应用内领取页失败：{err}"))?;
    let emit_app = app.clone();
    let payload = serde_json::json!({ "provider": provider, "accountKey": account_key.trim() });
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            let _ = emit_app.emit("provider-claim-closed", payload.clone());
        }
    });
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "tray-show", "显示主窗口", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出 AgentX", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("agentx-tray")
        .tooltip("AgentX")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => show_main_window(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}

async fn start_embedded_gateway(endpoint: GatewayEndpoint) {
    let config_path = default_config_path();
    let usage_path = default_data_dir().join("usage.jsonl");
    let fallback_url = "http://127.0.0.1:3426".to_string();

    let state = match AppState::load(config_path, usage_path).await {
        Ok(state) => state,
        Err(err) => {
            tracing::error!(%err, "failed to load AgentX config for desktop gateway");
            let _ = endpoint.0.set(fallback_url);
            return;
        }
    };

    let cfg = state.config_snapshot().await;
    let bind = cfg.gateway.bind.clone();
    let port = cfg.gateway.port;

    match tokio::net::TcpListener::bind((bind.as_str(), port)).await {
        Ok(listener) => {
            let url = match listener.local_addr() {
                Ok(addr) => format!("http://{addr}"),
                Err(_) => format!("http://{bind}:{port}"),
            };
            let _ = endpoint.0.set(url);
            if let Err(err) = agentx_gateway::run_listener(listener, state).await {
                tracing::error!(%err, "embedded gateway server exited");
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            // Another AgentX instance is already listening; reuse its gateway.
            tracing::info!(bind = %bind, port, "gateway port in use; desktop will connect to existing instance");
            let host = match bind.trim() {
                "" | "0.0.0.0" => "127.0.0.1".to_string(),
                "::" => "::1".to_string(),
                other => other.to_string(),
            };
            let host = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]")
            } else {
                host
            };
            let _ = endpoint.0.set(format!("http://{host}:{port}"));
        }
        Err(err) => {
            tracing::error!(%err, "failed to bind embedded gateway listener");
            let _ = endpoint.0.set(fallback_url);
        }
    }
}

/// Starts the Tauri application runtime.
pub fn run() {
    let endpoint = GatewayEndpoint(Arc::new(OnceCell::new()));
    let bg_endpoint = endpoint.clone();

    tauri::Builder::default()
        .manage(endpoint)
        .invoke_handler(tauri::generate_handler![
                    gateway_base_url,
                    open_directory,
                    open_external_url,
                    open_provider_claim_window
                ])
        .setup(move |app| {
            tauri::async_runtime::spawn(start_embedded_gateway(bg_endpoint));
            build_tray(app)?;
            if !load_preferences().start_minimized {
                show_main_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let preferences = load_preferences();
                if preferences.close_behavior == CloseBehavior::Quit {
                    tracing::info!("main window closed; quitting AgentX");
                    window.app_handle().exit(0);
                } else {
                    let _ = window.hide();
                    tracing::info!("main window hidden to system tray");
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to run AgentX desktop shell");
}
