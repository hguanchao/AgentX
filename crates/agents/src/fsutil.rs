use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::AgentError;

#[cfg(windows)]
pub fn default_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
}

#[cfg(not(windows))]
pub fn default_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<String>, AgentError> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(AgentError::io(path, err)),
    }
}

pub(crate) fn write_atomic(path: &Path, content: &str) -> Result<(), AgentError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| AgentError::io(parent, err))?;
    }
    let previous_permissions = fs::metadata(path).ok().map(|meta| meta.permissions());
    let file_name = path
        .file_name()
        .ok_or_else(|| AgentError::config(format!("无效的配置文件路径：{}", path.display())))?;
    let tmp_name = format!(
        ".{}.agentx-{}.tmp",
        file_name.to_string_lossy(),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);

    if let Err(err) = fs::write(&tmp_path, content) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AgentError::io(&tmp_path, err));
    }
    if let Some(permissions) = previous_permissions {
        let _ = fs::set_permissions(&tmp_path, permissions);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AgentError::io(path, err));
    }
    Ok(())
}

pub(crate) fn remove_if_exists(path: &Path) -> Result<(), AgentError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(AgentError::io(path, err)),
    }
}
