//! `plugins.json` persistence and plugin install directories.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a plugin was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Npm,
    Github,
    Local,
}

/// One plugin the user installed (row in `plugins.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    /// How it was added: `name@version` for npm, `github:owner/repo[#ref]` for a
    /// repository, or an absolute path for a local file/folder.
    pub spec: String,
    /// Package name (or file stem for a local single-file plugin).
    pub name: String,
    #[serde(default)]
    pub source: SourceKind,
    /// Folder under `plugins/packages/` for npm and GitHub installs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    #[serde(default)]
    pub added_at_ms: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PluginFile {
    #[serde(default)]
    plugins: Vec<PluginEntry>,
}

/// Files and `plugins.json` under the AgentX config directory.
#[derive(Debug, Clone)]
pub struct PluginStore {
    config_dir: PathBuf,
}

impl PluginStore {
    pub fn new(config_dir: PathBuf) -> Self {
        Self { config_dir }
    }

    pub fn config_dir(&self) -> &PathBuf {
        &self.config_dir
    }

    pub fn list_path(&self) -> PathBuf {
        self.config_dir.join("plugins.json")
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.config_dir.join("plugins")
    }

    /// Installed npm / GitHub packages live here, laid out by package name.
    pub fn packages_dir(&self) -> PathBuf {
        self.plugins_dir().join("packages")
    }

    /// Scratch space for downloads before they are moved into place.
    pub fn tmp_dir(&self) -> PathBuf {
        self.plugins_dir().join("tmp")
    }

    pub fn ensure_dirs(&self) -> Result<(), String> {
        fs::create_dir_all(self.packages_dir())
            .map_err(|err| format!("创建插件目录失败：{err}"))?;
        fs::create_dir_all(self.tmp_dir()).map_err(|err| format!("创建插件目录失败：{err}"))?;
        Ok(())
    }

    pub fn load(&self) -> Result<Vec<PluginEntry>, String> {
        let path = self.list_path();
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(format!("读取 plugins.json 失败：{err}")),
        };
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        let file: PluginFile =
            serde_json::from_str(&raw).map_err(|err| format!("plugins.json 解析失败：{err}"))?;
        Ok(file.plugins)
    }

    pub fn save(&self, entries: &[PluginEntry]) -> Result<(), String> {
        fs::create_dir_all(&self.config_dir).map_err(|err| format!("创建配置目录失败：{err}"))?;
        let file = PluginFile {
            plugins: entries.to_vec(),
        };
        let mut json = serde_json::to_string_pretty(&file)
            .map_err(|err| format!("序列化 plugins.json 失败：{err}"))?;
        json.push('\n');
        let path = self.list_path();
        let tmp = self
            .config_dir
            .join(format!(".plugins.json.tmp-{}", std::process::id()));
        fs::write(&tmp, json.as_bytes()).map_err(|err| format!("写入 plugins.json 失败：{err}"))?;
        if let Err(err) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("保存 plugins.json 失败：{err}"));
        }
        Ok(())
    }

    /// Absolute install folder for npm / GitHub plugins; `None` for local plugins.
    pub fn package_dir(&self, entry: &PluginEntry) -> Option<PathBuf> {
        match entry.source {
            SourceKind::Local => None,
            _ => {
                let rel = entry.dir.clone().unwrap_or_else(|| entry.name.clone());
                Some(self.packages_dir().join(rel))
            }
        }
    }

    /// Where the plugin's files can be read from right now.
    pub fn target(&self, entry: &PluginEntry) -> PathBuf {
        match entry.source {
            SourceKind::Local => PathBuf::from(&entry.spec),
            _ => self
                .packages_dir()
                .join(entry.dir.clone().unwrap_or_else(|| entry.name.clone())),
        }
    }
}

/// Inserts `entry` into the list, replacing the plugin it reinstalls while
/// keeping the user's enabled state, options and original install time.
pub fn upsert_entry(list: &mut Vec<PluginEntry>, mut entry: PluginEntry) -> bool {
    let existing = list.iter().position(|item| {
        if item.source != entry.source {
            return false;
        }
        match entry.source {
            SourceKind::Local => item.spec == entry.spec,
            _ => item.name == entry.name,
        }
    });
    if let Some(index) = existing {
        let old = &list[index];
        entry.off = old.off;
        entry.options = old.options.clone();
        entry.added_at_ms = old.added_at_ms;
        list[index] = entry;
        true
    } else {
        list.push(entry);
        false
    }
}
