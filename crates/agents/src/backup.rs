use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::fsutil::{read_optional, remove_if_exists, write_atomic};
use crate::{AgentContext, AgentError, AgentId};

const BACKUP_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupRecord {
    version: u32,
    agent_id: String,
    created_at_ms: u64,
    files: Vec<BackupFile>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupFile {
    path: PathBuf,
    existed: bool,
    content: Option<String>,
}

pub(crate) fn backup_path(ctx: &AgentContext, id: AgentId) -> PathBuf {
    ctx.backup_dir.join(format!("{}.json", id.as_str()))
}

/// Agents whose config cannot store the selected model (the model is chosen per
/// task in the app's own window) keep AgentX's choice in a small sidecar file.
fn selection_path(ctx: &AgentContext, id: AgentId) -> PathBuf {
    ctx.backup_dir.join(format!("{}.selection", id.as_str()))
}

pub(crate) fn selected_model(ctx: &AgentContext, id: AgentId) -> Option<String> {
    let content = fs::read_to_string(selection_path(ctx, id)).ok()?;
    let trimmed = content.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(crate) fn save_selected_model(
    ctx: &AgentContext,
    id: AgentId,
    model: &str,
) -> Result<(), AgentError> {
    let path = selection_path(ctx, id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| AgentError::io(parent, err))?;
        restrict_dir_permissions(parent);
    }
    write_atomic(&path, model)?;
    restrict_file_permissions(&path);
    Ok(())
}

pub(crate) fn backup_available(ctx: &AgentContext, id: AgentId) -> bool {
    backup_path(ctx, id).is_file()
}

/// Creates the pre-connect snapshot once; later model switches keep the original.
/// When AgentX starts touching additional config files later, they are appended
/// to the existing snapshot so disconnect still restores the pre-connect state.
pub(crate) fn ensure_backup(
    ctx: &AgentContext,
    id: AgentId,
    files: &[PathBuf],
) -> Result<bool, AgentError> {
    let path = backup_path(ctx, id);
    if path.is_file() {
        let content = read_optional(&path)?
            .ok_or_else(|| AgentError::config("配置备份损坏：文件不存在"))?;
        let mut record: BackupRecord = serde_json::from_str(&content)
            .map_err(|err| AgentError::config(format!("配置备份损坏：{err}")))?;
        if record.version != BACKUP_VERSION || record.agent_id != id.as_str() {
            return Err(AgentError::config("配置备份版本或 Agent 不匹配"));
        }
        let mut added = false;
        for file in files {
            if record.files.iter().any(|item| item.path == *file) {
                continue;
            }
            record.files.push(snapshot_file(file)?);
            added = true;
        }
        if added {
            write_record(&path, &record)?;
        }
        return Ok(false);
    }
    let mut snapshots = Vec::with_capacity(files.len());
    for file in files {
        snapshots.push(snapshot_file(file)?);
    }
    let record = BackupRecord {
        version: BACKUP_VERSION,
        agent_id: id.as_str().to_string(),
        created_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0),
        files: snapshots,
    };
    write_record(&path, &record)?;
    Ok(true)
}

fn snapshot_file(file: &Path) -> Result<BackupFile, AgentError> {
    match read_optional(file)? {
        Some(content) => Ok(BackupFile {
            path: file.to_path_buf(),
            existed: true,
            content: Some(content),
        }),
        None => Ok(BackupFile {
            path: file.to_path_buf(),
            existed: false,
            content: None,
        }),
    }
}

fn write_record(path: &Path, record: &BackupRecord) -> Result<(), AgentError> {
    let content = serde_json::to_string_pretty(record)
        .map_err(|err| AgentError::config(format!("保存配置备份失败：{err}")))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| AgentError::io(parent, err))?;
        restrict_dir_permissions(parent);
    }
    write_atomic(path, &format!("{content}\n"))?;
    restrict_file_permissions(path);
    Ok(())
}

pub(crate) fn restore_backup(ctx: &AgentContext, id: AgentId) -> Result<(), AgentError> {
    let path = backup_path(ctx, id);
    let content = read_optional(&path)?.ok_or(AgentError::NoBackup)?;
    let record: BackupRecord = serde_json::from_str(&content)
        .map_err(|err| AgentError::config(format!("配置备份损坏：{err}")))?;
    if record.version != BACKUP_VERSION || record.agent_id != id.as_str() {
        return Err(AgentError::config("配置备份版本或 Agent 不匹配"));
    }
    for file in &record.files {
        if file.existed {
            let content = file
                .content
                .as_deref()
                .ok_or_else(|| AgentError::config("配置备份缺少原始文件内容"))?;
            write_atomic(&file.path, content)?;
        } else {
            remove_if_exists(&file.path)?;
        }
    }
    remove_if_exists(&path)?;
    remove_if_exists(&selection_path(ctx, id))?;
    Ok(())
}

#[cfg(unix)]
fn restrict_dir_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict_dir_permissions(_path: &Path) {}

#[cfg(unix)]
fn restrict_file_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_file_permissions(_path: &Path) {}
