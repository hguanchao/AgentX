//! Inspecting provider-plugin packages on disk and classifying Magpie-only kinds.

use std::fs;
use std::path::Path;

use serde_json::Value;

/// `@magpie-community/opencode-zcode-auth` → `opencode-zcode-auth` for display.
pub fn short_name(package_name: &str) -> String {
    let base = package_name.rsplit('/').next().unwrap_or(package_name);
    for prefix in ["middleware-", "gateway-", "agent-", "tools-", "page-"] {
        if let Some(rest) = base.strip_prefix(prefix) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    base.to_string()
}

fn keywords_contain(pkg: &Value, keyword: &str) -> bool {
    pkg.get("keywords")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .any(|item| item == keyword)
        })
        .unwrap_or(false)
}

/// Whether package.json declares a Bun host entry (`main` or `exports`).
fn has_host_entry(pkg: &Value) -> bool {
    if let Some(main) = pkg.get("main").and_then(Value::as_str) {
        if !main.trim().is_empty() {
            return true;
        }
    }
    match pkg.get("exports") {
        Some(Value::String(value)) => !value.trim().is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    }
}

fn magpie_str<'a>(magpie: Option<&'a Value>, key: &str) -> Option<&'a str> {
    magpie
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Magpie 专有、AgentX 不支持的插件类型；返回用于提示的中文类型名。
/// 判定规则与 Magpie `internal/plugin/npmkind.go` 的 `manifestKind.kind()` 对齐。
pub fn unsupported_kind(pkg: &Value) -> Option<&'static str> {
    let magpie = pkg.get("magpie");
    let runs = has_host_entry(pkg);
    let has_middleware = magpie
        .and_then(|value| value.get("middleware").or_else(|| value.get("gateway")))
        .and_then(Value::as_str)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    if !runs && has_middleware {
        return Some("网关中间件");
    }
    if magpie_str(magpie, "agent").is_some() {
        return Some("Agent 集成");
    }
    let has_page = magpie
        .and_then(|value| value.get("page"))
        .and_then(|page| page.get("file"))
        .and_then(Value::as_str)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    if has_page && (!runs || keywords_contain(pkg, "magpie-page")) {
        return Some("页面扩展");
    }
    if runs && keywords_contain(pkg, "magpie-tools") {
        return Some("工具扩展");
    }
    if !runs && magpie_str(magpie, "hooks").is_some() {
        return Some("网关钩子");
    }
    None
}

/// 统一的「不支持」提示文案。
pub fn unsupported_kind_message(kind: &str) -> String {
    if kind == "网关中间件" {
        "AgentX 已移除网关中间件支持，只支持供应商接入插件（OpenCode auth 插件包）".into()
    } else {
        format!(
            "AgentX 不支持{kind}插件（Magpie 专属），只支持供应商接入插件（OpenCode auth 插件包）"
        )
    }
}

/// 读取本地包目录的 package.json 判断它是否属于 AgentX 不支持的 Magpie 插件类型。
pub fn inspect_unsupported_kind(target: &Path) -> Option<&'static str> {
    let meta = fs::metadata(target).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let raw = fs::read_to_string(target.join("package.json")).ok()?;
    let pkg: Value = serde_json::from_str(&raw).ok()?;
    unsupported_kind(&pkg)
}

/// Whether a package directory is a provider (OpenCode auth / pi) plugin:
/// it ships an `opencode*.{mjs,js,cjs}` entry or declares it in keywords.
fn is_provider_package(target: &Path, pkg: &Value) -> bool {
    if unsupported_kind(pkg).is_some() {
        return false;
    }
    let keywords_match = pkg
        .get("keywords")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .any(|keyword| matches!(keyword, "opencode" | "opencode-plugin" | "pi-package"))
        })
        .unwrap_or(false);
    if keywords_match {
        return true;
    }
    let has_entry = fs::read_dir(target)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                name.starts_with("opencode")
                    && (name.ends_with(".mjs") || name.ends_with(".js") || name.ends_with(".cjs"))
                    && entry.path().is_file()
            })
        })
        .unwrap_or(false);
    if has_entry {
        return true;
    }
    ["main", "module", "exports"].iter().any(|key| {
        pkg.get(*key)
            .map(|value| value.to_string().to_ascii_lowercase().contains("opencode"))
            .unwrap_or(false)
    })
}

/// What a Magpie 「供应商接入」 (OpenCode provider/auth or pi) package declares.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderPackage {
    pub name: String,
    pub title: String,
    pub version: Option<String>,
    pub description: Option<String>,
    /// Example options from `magpie.options`, also used to prefill the editor.
    pub options_example: Option<Value>,
}

/// Reads a folder as a Magpie provider-plugin package.
pub fn inspect_provider_package(target: &Path) -> Result<ProviderPackage, String> {
    let meta = fs::metadata(target).map_err(|err| format!("读取插件路径失败：{err}"))?;
    if !meta.is_dir() {
        return Err(
            "不是 Magpie 供应商接入插件：需要 npm 包目录（AgentX 已移除单文件网关中间件支持）"
                .into(),
        );
    }
    let pkg_path = target.join("package.json");
    let raw = fs::read_to_string(&pkg_path)
        .map_err(|_| "不是 Magpie 供应商接入插件：文件夹中没有 package.json".to_string())?;
    let pkg: Value =
        serde_json::from_str(&raw).map_err(|err| format!("package.json 解析失败：{err}"))?;
    if let Some(kind) = unsupported_kind(&pkg) {
        return Err(unsupported_kind_message(kind));
    }
    if !is_provider_package(target, &pkg) {
        return Err(
            "不是 Magpie 供应商接入插件：缺少 opencode 入口（opencode.mjs）或 keywords 未声明 opencode / pi-package"
                .into(),
        );
    }
    let dir_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("plugin");
    let name = pkg
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| dir_name.to_string());
    let magpie = pkg.get("magpie");
    let own_title = magpie
        .and_then(|m| m.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 80 && !s.contains('\n'))
        .map(str::to_string);
    let summary = magpie
        .and_then(|m| m.get("summary"))
        .and_then(|summary| summary.get("zh").or_else(|| summary.get("en")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let description = summary.or_else(|| {
        pkg.get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });
    let options_example = magpie
        .and_then(|m| m.get("options"))
        .filter(|value| value.is_object())
        .cloned();
    let version = pkg
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(ProviderPackage {
        title: own_title.unwrap_or_else(|| name.clone()),
        name,
        version,
        description,
        options_example,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn recognizes_provider_packages_by_entry_or_keywords() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("demo-auth");
        write(
            &pkg.join("package.json"),
            r#"{"name":"demo-auth","version":"1.2.0","magpie":{"name":"Demo Auth","options":{"region":"cn"}}}"#,
        );
        assert!(inspect_provider_package(&pkg).is_err());
        write(&pkg.join("opencode.mjs"), "export default {}");
        let found = inspect_provider_package(&pkg).unwrap();
        assert_eq!(found.name, "demo-auth");
        assert_eq!(found.title, "Demo Auth");
        assert_eq!(found.version.as_deref(), Some("1.2.0"));
        assert_eq!(
            found.options_example,
            Some(serde_json::json!({"region": "cn"}))
        );

        let keywords = dir.path().join("kw-auth");
        write(
            &keywords.join("package.json"),
            r#"{"name":"kw-auth","keywords":["opencode-plugin"]}"#,
        );
        assert_eq!(inspect_provider_package(&keywords).unwrap().name, "kw-auth");
    }

    #[test]
    fn magpie_only_kinds_are_rejected_as_providers() {
        let dir = tempfile::tempdir().unwrap();
        let cases = [
            (
                "middleware-plugin",
                r#"{"name":"middleware-plugin","magpie":{"middleware":"model-map.middleware.js"}}"#,
                "网关中间件",
            ),
            (
                "agent-plugin",
                r#"{"name":"agent-plugin","main":"./index.mjs","magpie":{"agent":"./x.agent.js"}}"#,
                "Agent 集成",
            ),
            (
                "page-plugin",
                r#"{"name":"page-plugin","keywords":["magpie","magpie-page"],"magpie":{"page":{"file":"page/index.html"}}}"#,
                "页面扩展",
            ),
            (
                "tools-plugin",
                r#"{"name":"tools-plugin","main":"./index.mjs","keywords":["opencode-plugin","magpie-tools"]}"#,
                "工具扩展",
            ),
        ];
        for (name, manifest, kind) in cases {
            let pkg = dir.path().join(name);
            write(&pkg.join("package.json"), manifest);
            write(&pkg.join("index.mjs"), "export default {}");
            let err = inspect_provider_package(&pkg).unwrap_err();
            assert!(err.contains(kind), "{err}");
            assert_eq!(inspect_unsupported_kind(&pkg), Some(kind));
        }
    }

    #[test]
    fn short_name_strips_community_prefixes() {
        assert_eq!(
            short_name("@magpie-community/opencode-workbuddy-auth"),
            "opencode-workbuddy-auth"
        );
        assert_eq!(short_name("@scope/tools-calc"), "calc");
    }
}
