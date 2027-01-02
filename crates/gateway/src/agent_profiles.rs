//! Agent 配置方案：保存已接入 Agent 的模型选择，支持一键应用与配置漂移检测。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const MAX_PROFILES: usize = 50;
const MAX_NAME_CHARS: usize = 48;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentProfileEntry {
    pub agent_id: String,
    #[serde(default)]
    pub agent_name: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentProfile {
    pub id: String,
    pub name: String,
    pub entries: Vec<AgentProfileEntry>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug)]
pub(crate) enum CreateProfileError {
    Invalid(String),
    Duplicate(String),
}

pub(crate) struct AgentProfileStore {
    profiles: Mutex<Vec<AgentProfile>>,
    path: PathBuf,
}

impl AgentProfileStore {
    pub(crate) fn load(path: PathBuf) -> Self {
        let profiles = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<AgentProfile>>(&raw).ok())
            .unwrap_or_default();
        Self {
            profiles: Mutex::new(profiles),
            path,
        }
    }

    fn save(path: &Path, profiles: &[AgentProfile]) {
        let Ok(json) = serde_json::to_string_pretty(profiles) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub(crate) fn list(&self) -> Vec<AgentProfile> {
        let mut out = self
            .profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        out
    }

    pub(crate) fn get(&self, id: &str) -> Option<AgentProfile> {
        self.profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
    }

    pub(crate) fn create(
        &self,
        name: &str,
        entries: Vec<AgentProfileEntry>,
        now: i64,
    ) -> Result<AgentProfile, CreateProfileError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CreateProfileError::Invalid("方案名称不能为空".into()));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(CreateProfileError::Invalid(format!(
                "方案名称不能超过 {MAX_NAME_CHARS} 个字符"
            )));
        }
        if entries.is_empty() {
            return Err(CreateProfileError::Invalid(
                "当前没有已接入的 Agent，无法保存配置方案".into(),
            ));
        }
        let mut profiles = self
            .profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if profiles.iter().any(|profile| profile.name == name) {
            return Err(CreateProfileError::Duplicate(format!(
                "方案「{name}」已存在，请更换名称"
            )));
        }
        let profile = AgentProfile {
            id: format!("prof-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            name: name.to_string(),
            entries,
            created_at_ms: now,
            updated_at_ms: now,
        };
        profiles.push(profile.clone());
        profiles.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        profiles.truncate(MAX_PROFILES);
        Self::save(&self.path, &profiles);
        Ok(profile)
    }

    pub(crate) fn delete(&self, id: &str) -> bool {
        let mut profiles = self
            .profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = profiles.len();
        profiles.retain(|profile| profile.id != id);
        if profiles.len() != before {
            Self::save(&self.path, &profiles);
            true
        } else {
            false
        }
    }
}

/// 与 usage.jsonl 位于同一数据目录。
pub(crate) fn store_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("agent-profiles.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_creates_lists_deletes_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path_in(dir.path());
        let store = AgentProfileStore::load(path.clone());
        let entries = vec![AgentProfileEntry {
            agent_id: "codex".into(),
            agent_name: "Codex".into(),
            model: "a/m1".into(),
        }];
        assert!(matches!(
            store.create("  ", entries.clone(), 1),
            Err(CreateProfileError::Invalid(_))
        ));
        assert!(matches!(
            store.create("日常", vec![], 1),
            Err(CreateProfileError::Invalid(_))
        ));
        let created = store.create("日常", entries.clone(), 100).unwrap();
        assert_eq!(created.name, "日常");
        assert_eq!(created.entries.len(), 1);
        assert!(matches!(
            store.create("日常", entries, 200),
            Err(CreateProfileError::Duplicate(_))
        ));

        let reloaded = AgentProfileStore::load(path.clone());
        assert_eq!(reloaded.list().len(), 1);
        assert!(reloaded.get(&created.id).is_some());
        assert!(reloaded.delete(&created.id));
        assert!(!reloaded.delete(&created.id));
        assert!(AgentProfileStore::load(path).list().is_empty());
    }
}
