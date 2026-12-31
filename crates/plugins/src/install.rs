//! Installing Magpie middleware plugins from npm, GitHub or a local path.

use std::fs;
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha512};

use crate::package::{inspect_provider_package, unsupported_kind_message};
use crate::store::{PluginEntry, PluginStore, SourceKind};

/// Upper bound for a downloaded plugin archive.
const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Io(String),
}

impl From<PluginError> for String {
    fn from(err: PluginError) -> Self {
        err.to_string()
    }
}

/// A parsed install request before anything touches the network or disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSpec {
    Local(PathBuf),
    Npm {
        name: String,
        version: Option<String>,
    },
    Github {
        owner: String,
        repo: String,
        git_ref: Option<String>,
    },
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Whether `spec` names a file or folder rather than a package (same rules as Magpie).
fn is_path_spec(spec: &str) -> bool {
    if spec.starts_with("file://")
        || spec.starts_with('.')
        || spec.starts_with('/')
        || spec.starts_with('\\')
    {
        return true;
    }
    let bytes = spec.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn valid_pkg_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.starts_with('_')
        && part.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '.' | '_' | '~')
        })
}

fn valid_pkg_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix('@') {
        match rest.split_once('/') {
            Some((scope, pkg)) => valid_pkg_part(scope) && valid_pkg_part(pkg),
            None => false,
        }
    } else {
        !name.contains('/') && valid_pkg_part(name)
    }
}

fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && !version
            .chars()
            .any(|ch| ch.is_whitespace() || ch == '/' || ch == '\\')
}

fn valid_repo_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && part
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn split_git_ref(input: &str) -> (&str, Option<String>) {
    match input.split_once('#') {
        Some((base, git_ref)) => {
            let trimmed = git_ref.trim();
            (base, (!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        None => (input, None),
    }
}

fn parse_github(input: &str) -> Option<ParsedSpec> {
    let (base, git_ref) = split_git_ref(input.trim());
    let mut rest: Option<&str> = None;
    if let Some(value) = base.strip_prefix("github:") {
        rest = Some(value);
    } else if let Some(value) = base
        .strip_prefix("https://github.com/")
        .or_else(|| base.strip_prefix("http://github.com/"))
        .or_else(|| base.strip_prefix("git+https://github.com/"))
    {
        rest = Some(value);
    } else if !base.starts_with('@') && base.matches('/').count() == 1 {
        rest = Some(base);
    }
    let rest = rest?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let (owner, repo) = rest.split_once('/')?;
    if !valid_repo_part(owner) || !valid_repo_part(repo) {
        return None;
    }
    Some(ParsedSpec::Github {
        owner: owner.to_string(),
        repo: repo.to_string(),
        git_ref,
    })
}

fn parse_npm(input: &str) -> Result<ParsedSpec, PluginError> {
    let (name, version) = if let Some(rest) = input.strip_prefix('@') {
        match rest.split_once('@') {
            Some((base, version)) => (format!("@{base}"), Some(version.to_string())),
            None => (input.to_string(), None),
        }
    } else {
        match input.split_once('@') {
            Some((name, version)) => (name.to_string(), Some(version.to_string())),
            None => (input.to_string(), None),
        }
    };
    if let Some(version) = &version {
        if !valid_version(version) {
            return Err(PluginError::Invalid(format!("版本号无效：{version}")));
        }
    }
    if !valid_pkg_name(&name) {
        return Err(PluginError::Invalid(format!(
            "无法识别的插件「{input}」：请输入 npm 包名、GitHub 仓库（owner/repo）或本地路径"
        )));
    }
    Ok(ParsedSpec::Npm { name, version })
}

/// 已移除的中间件短名与 Magpie 专属类型包名直接拒绝，避免再去 npm 查询或误装。
fn rejected_spec_message(input: &str) -> Option<String> {
    let lower = input.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "model-map" | "system-prompt" | "param-override" | "word-guard" | "think-tags"
    ) {
        return Some(unsupported_kind_message("网关中间件"));
    }
    if let Some(rest) = lower.strip_prefix("@magpie-community/") {
        let package = rest.split('@').next().unwrap_or("");
        if package.starts_with("middleware-") || package.starts_with("gateway-") {
            return Some(unsupported_kind_message("网关中间件"));
        }
        if package.starts_with("agent-") {
            return Some(unsupported_kind_message("Agent 集成"));
        }
        if package.starts_with("page-") {
            return Some(unsupported_kind_message("页面扩展"));
        }
        if package.starts_with("tools-") {
            return Some(unsupported_kind_message("工具扩展"));
        }
    }
    None
}

/// Classifies user input into a local path, GitHub repository or npm package.
pub fn parse_spec(input: &str) -> Result<ParsedSpec, PluginError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(PluginError::Invalid(
            "请输入要安装的插件：npm 包名、GitHub 仓库或本地路径".into(),
        ));
    }
    if is_path_spec(input) {
        let raw = input.strip_prefix("file://").unwrap_or(input);
        let path = std::path::absolute(Path::new(raw))
            .map_err(|err| PluginError::Invalid(format!("无法解析本地路径：{err}")))?;
        return Ok(ParsedSpec::Local(path));
    }
    if let Some(message) = rejected_spec_message(input) {
        return Err(PluginError::Invalid(message));
    }
    if let Some(parsed) = parse_github(input) {
        return Ok(parsed);
    }
    parse_npm(input)
}

fn percent_encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn encode_branch(git_ref: &str) -> String {
    git_ref
        .split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Debug, Deserialize)]
struct NpmManifest {
    name: Option<String>,
    version: Option<String>,
    dist: Option<NpmDist>,
}

#[derive(Debug, Deserialize)]
struct NpmDist {
    tarball: Option<String>,
    integrity: Option<String>,
}

async fn download_limited(
    client: &reqwest::Client,
    url: &str,
    accept: Option<&str>,
    timeout: Duration,
    missing: PluginError,
) -> Result<Vec<u8>, PluginError> {
    let mut request = client
        .get(url)
        .header(USER_AGENT, format!("antx/{}", env!("CARGO_PKG_VERSION")))
        .timeout(timeout);
    if let Some(accept) = accept {
        request = request.header(ACCEPT, accept);
    }
    let response = request
        .send()
        .await
        .map_err(|err| PluginError::Network(format!("下载失败：{err}")))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(missing);
    }
    if !status.is_success() {
        return Err(PluginError::Network(format!("下载失败：HTTP {status}")));
    }
    if let Some(len) = response.content_length() {
        if len as usize > MAX_DOWNLOAD_BYTES {
            return Err(PluginError::Invalid(format!(
                "插件包过大（{} MiB，上限 {} MiB）",
                len / 1024 / 1024,
                MAX_DOWNLOAD_BYTES / 1024 / 1024
            )));
        }
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|err| PluginError::Network(format!("下载失败：{err}")))?;
    if bytes.len() > MAX_DOWNLOAD_BYTES {
        return Err(PluginError::Invalid(format!(
            "插件包过大（上限 {} MiB）",
            MAX_DOWNLOAD_BYTES / 1024 / 1024
        )));
    }
    Ok(bytes.to_vec())
}

fn verify_integrity(bytes: &[u8], integrity: &str) -> Result<(), PluginError> {
    for token in integrity.split_whitespace() {
        if let Some(encoded) = token.strip_prefix("sha512-") {
            let Ok(expected) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
                continue;
            };
            let actual = Sha512::digest(bytes);
            if actual.as_slice() != expected.as_slice() {
                return Err(PluginError::Invalid(
                    "下载内容校验失败：npm integrity 不匹配".into(),
                ));
            }
            return Ok(());
        }
    }
    Ok(())
}

/// Extracts a `.tar.gz` into `dest`, dropping the archive's first path component
/// (`package/` for npm, `repo-ref/` for GitHub).
fn extract_tar_gz(bytes: &[u8], dest: &Path) -> Result<(), PluginError> {
    let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|err| PluginError::Invalid(format!("解析压缩包失败：{err}")))?;
    for entry in entries {
        let mut entry =
            entry.map_err(|err| PluginError::Invalid(format!("解析压缩包失败：{err}")))?;
        let path = entry
            .path()
            .map_err(|err| PluginError::Invalid(format!("解析压缩包路径失败：{err}")))?
            .into_owned();
        let mut comps = path.components();
        let Some(Component::Normal(_top)) = comps.next() else {
            continue;
        };
        let mut rel = PathBuf::new();
        let mut safe = true;
        for comp in comps {
            match comp {
                Component::Normal(part) => rel.push(part),
                Component::CurDir => {}
                _ => {
                    safe = false;
                    break;
                }
            }
        }
        if !safe || rel.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(&rel);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&out)
                .map_err(|err| PluginError::Io(format!("解压插件失败：{err}")))?;
        } else if kind.is_file() {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| PluginError::Io(format!("解压插件失败：{err}")))?;
            }
            entry
                .unpack(&out)
                .map_err(|err| PluginError::Io(format!("解压插件失败：{err}")))?;
        }
    }
    Ok(())
}

fn temp_dir(store: &PluginStore, prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    store
        .tmp_dir()
        .join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

/// Moves a staged plugin folder into `plugins/packages/<name>`, replacing an older copy.
fn promote_staged(staged: &Path, dest: &Path) -> Result<(), PluginError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| PluginError::Io(format!("创建插件目录失败：{err}")))?;
    }
    if dest.exists() {
        fs::remove_dir_all(dest)
            .map_err(|err| PluginError::Io(format!("替换旧版本插件失败：{err}")))?;
    }
    if let Err(err) = fs::rename(staged, dest) {
        let _ = fs::remove_dir_all(staged);
        return Err(PluginError::Io(format!("安装插件文件失败：{err}")));
    }
    Ok(())
}

fn install_local(path: PathBuf) -> Result<PluginEntry, PluginError> {
    let provider = inspect_provider_package(&path).map_err(PluginError::Invalid)?;
    Ok(PluginEntry {
        spec: path.to_string_lossy().to_string(),
        name: provider.name,
        source: SourceKind::Local,
        dir: None,
        version: provider.version,
        off: false,
        options: None,
        added_at_ms: now_ms(),
    })
}

async fn install_npm(
    client: &reqwest::Client,
    store: &PluginStore,
    name: &str,
    version: Option<&str>,
) -> Result<PluginEntry, PluginError> {
    let reference = version.unwrap_or("latest");
    let url = format!(
        "https://registry.npmjs.org/{}/{}",
        name.replace('/', "%2f"),
        percent_encode(reference)
    );
    let missing = PluginError::NotFound(format!("npm 上找不到包或版本：{name}@{reference}"));
    let response = client
        .get(&url)
        .header(USER_AGENT, format!("antx/{}", env!("CARGO_PKG_VERSION")))
        .header(ACCEPT, "application/json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|err| PluginError::Network(format!("连接 npm registry 失败：{err}")))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(missing);
    }
    if !status.is_success() {
        return Err(PluginError::Network(format!(
            "npm registry 返回 HTTP {status}"
        )));
    }
    let manifest: NpmManifest = response
        .json()
        .await
        .map_err(|err| PluginError::Network(format!("解析 npm 包信息失败：{err}")))?;
    let resolved_version = manifest
        .version
        .clone()
        .ok_or_else(|| PluginError::Invalid("npm 包信息缺少版本号".into()))?;
    let dist = manifest
        .dist
        .as_ref()
        .ok_or_else(|| PluginError::Invalid("npm 包信息缺少下载地址".into()))?;
    let tarball = dist
        .tarball
        .clone()
        .ok_or_else(|| PluginError::Invalid("npm 包信息缺少下载地址".into()))?;

    let bytes = download_limited(
        client,
        &tarball,
        Some("application/octet-stream"),
        Duration::from_secs(90),
        PluginError::Network(format!("下载 {name}@{resolved_version} 失败：文件不存在")),
    )
    .await?;
    if let Some(integrity) = dist.integrity.as_deref() {
        verify_integrity(&bytes, integrity)?;
    }

    store.ensure_dirs().map_err(PluginError::Io)?;
    let staged = temp_dir(store, "npm");
    fs::create_dir_all(&staged)
        .map_err(|err| PluginError::Io(format!("创建临时目录失败：{err}")))?;
    let result = (|| -> Result<PluginEntry, PluginError> {
        extract_tar_gz(&bytes, &staged)?;
        let provider = inspect_provider_package(&staged)
            .map_err(|err| PluginError::Invalid(format!("{name} 不是受支持的插件：{err}")))?;
        let package_name = provider.name.clone();
        let manifest_name = manifest
            .name
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| package_name.clone());
        if manifest_name != name || package_name != name {
            return Err(PluginError::Invalid(format!(
                "包内容与请求不一致：期望 {name}，包内为 {}",
                if manifest_name != name {
                    manifest_name
                } else {
                    package_name
                }
            )));
        }
        let dest = store.packages_dir().join(name);
        promote_staged(&staged, &dest)?;
        Ok(PluginEntry {
            spec: format!("{name}@{resolved_version}"),
            name: name.to_string(),
            source: SourceKind::Npm,
            dir: Some(name.to_string()),
            version: Some(resolved_version.clone()),
            off: false,
            options: None,
            added_at_ms: now_ms(),
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    result
}

async fn github_default_branch(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
) -> Option<String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}");
    let response = client
        .get(&url)
        .header(USER_AGENT, format!("antx/{}", env!("CARGO_PKG_VERSION")))
        .header(ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: Value = response.json().await.ok()?;
    value
        .get("default_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
        .map(str::to_string)
}

async fn install_github(
    client: &reqwest::Client,
    store: &PluginStore,
    owner: &str,
    repo: &str,
    git_ref: Option<&str>,
) -> Result<PluginEntry, PluginError> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(git_ref) = git_ref {
        candidates.push(git_ref.to_string());
    } else {
        if let Some(branch) = github_default_branch(client, owner, repo).await {
            candidates.push(branch);
        }
        for fallback in ["main", "master"] {
            if !candidates.iter().any(|branch| branch == fallback) {
                candidates.push(fallback.to_string());
            }
        }
    }

    let mut downloaded: Option<(String, Vec<u8>)> = None;
    let mut last_error: Option<PluginError> = None;
    for branch in candidates {
        let url = format!(
            "https://codeload.github.com/{owner}/{repo}/tar.gz/{}",
            encode_branch(&branch)
        );
        match download_limited(
            client,
            &url,
            Some("application/gzip"),
            Duration::from_secs(120),
            PluginError::NotFound(format!("找不到 GitHub 仓库或分支：{owner}/{repo}#{branch}")),
        )
        .await
        {
            Ok(bytes) => {
                downloaded = Some((branch, bytes));
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let Some((branch, bytes)) = downloaded else {
        return Err(last_error.unwrap_or_else(|| {
            PluginError::NotFound(format!("找不到 GitHub 仓库：{owner}/{repo}"))
        }));
    };
    let _ = branch;

    store.ensure_dirs().map_err(PluginError::Io)?;
    let staged = temp_dir(store, "github");
    fs::create_dir_all(&staged)
        .map_err(|err| PluginError::Io(format!("创建临时目录失败：{err}")))?;
    let result = (|| -> Result<PluginEntry, PluginError> {
        extract_tar_gz(&bytes, &staged)?;
        let provider = inspect_provider_package(&staged).map_err(|err| {
            PluginError::Invalid(format!(
                "GitHub 仓库 {owner}/{repo} 不是受支持的插件：{err}"
            ))
        })?;
        let name = provider.name.clone();
        let version = provider.version.clone();
        let dest = store.packages_dir().join(&name);
        promote_staged(&staged, &dest)?;
        let spec = match git_ref {
            Some(reference) => format!("github:{owner}/{repo}#{reference}"),
            None => format!("github:{owner}/{repo}"),
        };
        Ok(PluginEntry {
            spec,
            name: name.clone(),
            source: SourceKind::Github,
            dir: Some(name),
            version,
            off: false,
            options: None,
            added_at_ms: now_ms(),
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    result
}

/// Downloads and validates a plugin, returning the entry to record in `plugins.json`.
pub async fn prepare_install(
    client: &reqwest::Client,
    store: &PluginStore,
    input: &str,
) -> Result<PluginEntry, PluginError> {
    match parse_spec(input)? {
        ParsedSpec::Local(path) => install_local(path),
        ParsedSpec::Npm { name, version } => {
            install_npm(client, store, &name, version.as_deref()).await
        }
        ParsedSpec::Github {
            owner,
            repo,
            git_ref,
        } => install_github(client, store, &owner, &repo, git_ref.as_deref()).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_npm_specs() {
        assert_eq!(
            parse_spec("@magpie-community/opencode-zcode-auth").unwrap(),
            ParsedSpec::Npm {
                name: "@magpie-community/opencode-zcode-auth".into(),
                version: None
            }
        );
        assert_eq!(
            parse_spec("@magpie-community/opencode-zcode-auth@0.1.93").unwrap(),
            ParsedSpec::Npm {
                name: "@magpie-community/opencode-zcode-auth".into(),
                version: Some("0.1.93".into())
            }
        );
        assert_eq!(
            parse_spec("some-plugin@latest").unwrap(),
            ParsedSpec::Npm {
                name: "some-plugin".into(),
                version: Some("latest".into())
            }
        );
    }

    #[test]
    fn rejects_removed_middleware_and_magpie_only_packages() {
        for input in [
            "model-map",
            "@magpie-community/middleware-model-map",
            "@magpie-community/middleware-model-map@0.2.0",
        ] {
            let err = parse_spec(input).unwrap_err().to_string();
            assert!(err.contains("已移除网关中间件支持"), "{input}: {err}");
        }
        for (input, kind) in [
            ("@magpie-community/agent-agy", "Agent 集成"),
            ("@magpie-community/page-day-card", "页面扩展"),
            ("@magpie-community/tools-calc", "工具扩展"),
        ] {
            let err = parse_spec(input).unwrap_err().to_string();
            assert!(err.contains(kind), "{input}: {err}");
        }
    }

    #[test]
    fn parses_github_specs() {
        assert_eq!(
            parse_spec("magpie-community/plugins").unwrap(),
            ParsedSpec::Github {
                owner: "magpie-community".into(),
                repo: "plugins".into(),
                git_ref: None
            }
        );
        assert_eq!(
            parse_spec("github:someone/word-guard#v1").unwrap(),
            ParsedSpec::Github {
                owner: "someone".into(),
                repo: "word-guard".into(),
                git_ref: Some("v1".into())
            }
        );
        assert_eq!(
            parse_spec("https://github.com/someone/plugin-with-page").unwrap(),
            ParsedSpec::Github {
                owner: "someone".into(),
                repo: "plugin-with-page".into(),
                git_ref: None
            }
        );
    }

    #[test]
    fn rejects_unknown_input() {
        assert!(parse_spec("not a package!").is_err());
        assert!(parse_spec("").is_err());
        assert!(parse_spec("@scope/").is_err());
    }

    #[test]
    fn parses_local_paths() {
        let parsed = parse_spec("./provider-plugin").unwrap();
        match parsed {
            ParsedSpec::Local(path) => assert!(path.is_absolute()),
            other => panic!("expected local path, got {other:?}"),
        }
    }
}
