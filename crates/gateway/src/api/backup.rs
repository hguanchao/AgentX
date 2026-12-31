use std::path::Path as FsPath;

use agentx_config::AppConfig;
use axum::extract::State;
use axum::Json;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::{now_ms, AppState};

const BACKUP_FORMAT: &str = "agentx-backup";
const BACKUP_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupCredentials {
    vault: String,
    key: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BackupFile {
    format: String,
    version: u32,
    exported_at_ms: i64,
    config: AppConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credentials: Option<BackupCredentials>,
}

async fn read_optional_file(path: &FsPath) -> Result<Option<Vec<u8>>, ApiError> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ApiError::internal(format!(
            "读取文件失败（{}）：{err}",
            path.display()
        ))),
    }
}

pub(super) async fn export_backup(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let config = state.config_snapshot().await;
    let config_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let vault = read_optional_file(&config_dir.join("credentials.enc")).await?;
    let key = read_optional_file(&config_dir.join("credentials.key")).await?;
    let credentials = match (vault, key) {
        (Some(vault), Some(key)) => Some(BackupCredentials {
            vault: B64.encode(vault),
            key: B64.encode(key),
        }),
        _ => None,
    };
    let data_dir = state
        .inner
        .usage_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let backup_dir = data_dir.join("backups");
    tokio::fs::create_dir_all(&backup_dir)
        .await
        .map_err(|err| ApiError::internal(format!("创建备份目录失败：{err}")))?;
    let timestamp = now_ms();
    let file_name = format!("agentx-backup-{timestamp}.json");
    let path = backup_dir.join(&file_name);
    let backup = BackupFile {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at_ms: timestamp,
        config,
        credentials,
    };
    let includes_credentials = backup.credentials.is_some();
    let json = serde_json::to_string_pretty(&backup)
        .map_err(|err| ApiError::internal(format!("生成配置备份失败：{err}")))?;
    tokio::fs::write(&path, format!("{json}\n"))
        .await
        .map_err(|err| ApiError::internal(format!("写入配置备份失败：{err}")))?;
    Ok(Json(json!({
        "fileName": file_name,
        "path": path.to_string_lossy(),
        "includesCredentials": includes_credentials,
    })))
}

pub(super) async fn import_backup(
    State(state): State<AppState>,
    Json(backup): Json<BackupFile>,
) -> Result<Json<Value>, ApiError> {
    if backup.format != BACKUP_FORMAT {
        return Err(ApiError::bad_request("备份文件格式不受支持"));
    }
    if backup.version != BACKUP_VERSION {
        return Err(ApiError::bad_request("备份文件版本不受支持"));
    }
    backup
        .config
        .validate()
        .map_err(|err| ApiError::bad_request(format!("备份配置无效：{err}")))?;

    let decoded_credentials = match &backup.credentials {
        Some(credentials) => {
            let vault = B64
                .decode(credentials.vault.trim())
                .map_err(|_| ApiError::bad_request("备份中的凭据数据无效"))?;
            let key = B64
                .decode(credentials.key.trim())
                .map_err(|_| ApiError::bad_request("备份中的凭据数据无效"))?;
            if key.len() != 32 || vault.is_empty() {
                return Err(ApiError::bad_request("备份中的凭据数据无效"));
            }
            Some((vault, key))
        }
        None => None,
    };

    let config_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    if let Some((vault, key)) = decoded_credentials {
        tokio::fs::create_dir_all(&config_dir)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据目录失败：{err}")))?;
        tokio::fs::write(config_dir.join("credentials.enc"), vault)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据库失败：{err}")))?;
        tokio::fs::write(config_dir.join("credentials.key"), key)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据密钥失败：{err}")))?;
    }
    state
        .inner
        .config_store
        .save(&backup.config)
        .await
        .map_err(|err| ApiError::internal(format!("写入配置失败：{err}")))?;

    Ok(Json(json!({ "restartRequired": true })))
}
