//! AgentX desktop shell built on Tauri v2.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentx_config::{default_config_path, default_data_dir, AppConfig, CloseBehavior};
use agentx_gateway::AppState;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tokio::sync::OnceCell;

/// Shared cell holding the base URL of the embedded (or already running)
/// local gateway once bound.
#[derive(Clone)]
struct GatewayEndpoint(Arc<OnceCell<String>>);

#[tauri::command]
fn gateway_base_url(endpoint: tauri::State<'_, GatewayEndpoint>) -> String {
    endpoint
        .0
        .get()
        .cloned()
        .unwrap_or_else(|| "http://127.0.0.1:3426".to_string())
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
            let _ = endpoint.0.set(format!("http://127.0.0.1:{port}"));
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
                    open_external_url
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
