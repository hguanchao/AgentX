//! Node runtime used by the built-in subscription provider host.
//!
//! AgentX no longer ships Bun. The provider host runs on Node 22 (LTS); a
//! system `node` on PATH is reused when present, otherwise the pinned
//! Windows x64/arm64 archive is downloaded from nodejs.org (or the npmmirror
//! mirror), verified against Node's published SHA-256 sum and unpacked as
//! `runtimes/node/<version>/node.exe` under the AgentX config directory.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

pub const NODE_VERSION: &str = "22.12.0";

fn node_exe_name() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

/// Node's archive build name for this machine, e.g. `win-x64`.
fn target() -> Result<&'static str, String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("win-x64"),
        ("windows", "aarch64") => Ok("win-arm64"),
        (os, arch) => Err(format!(
            "Node 运行时暂不支持当前平台：{os}/{arch}，请安装 Node 22 并加入 PATH"
        )),
    }
}

fn archive_name(target: &str) -> String {
    format!("node-v{NODE_VERSION}-{target}.zip")
}

/// SHA-256 of the pinned Node archives, from nodejs.org's SHASUMS256.txt.
fn expected_sha256(target: &str) -> Option<&'static str> {
    match target {
        "win-x64" => Some("2b8f2256382f97ad51e29ff71f702961af466c4616393f767455501e6aece9b8"),
        "win-arm64" => Some("17401720af48976e3f67c41e8968a135fb49ca1f88103a92e0e8c70605763854"),
        _ => None,
    }
}

fn node_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("runtimes").join("node").join(NODE_VERSION)
}

fn find_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(node_exe_name());
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// A usable Node binary if one is already available (no download).
///
/// `AGENTX_NODE` overrides the managed runtime for development and tests;
/// otherwise a managed runtime or a `node` on PATH is reused.
pub fn cached_node(config_dir: &Path) -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("AGENTX_NODE") {
        let path = PathBuf::from(override_path.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = node_dir(config_dir).join(node_exe_name());
    if exe.is_file() {
        return Some(exe);
    }
    find_on_path()
}

/// Returns a Node binary, downloading and unpacking the pinned release
/// when no managed or system runtime is available.
pub async fn ensure_node(config_dir: &Path, client: &reqwest::Client) -> Result<PathBuf, String> {
    if let Some(path) = cached_node(config_dir) {
        return Ok(path);
    }
    let target = target()?;
    let archive = archive_name(target);
    let urls = [
        format!("https://nodejs.org/dist/v{NODE_VERSION}/{archive}"),
        format!("https://npmmirror.com/mirrors/node/v{NODE_VERSION}/{archive}"),
    ];
    let mut bytes = None;
    let mut last_error = String::new();
    for url in urls {
        let response = match client
            .get(&url)
            .timeout(Duration::from_secs(300))
            .send()
            .await
        {
            Ok(response) => response,
            Err(err) => {
                last_error = format!("{url}：{err}");
                continue;
            }
        };
        if !response.status().is_success() {
            last_error = format!("{url}：HTTP {}", response.status());
            continue;
        }
        match response.bytes().await {
            Ok(data) => {
                bytes = Some(data.to_vec());
                break;
            }
            Err(err) => last_error = format!("{url}：{err}"),
        }
    }
    let bytes = bytes.ok_or_else(|| format!("下载 Node 运行时失败：{last_error}"))?;
    if let Some(expected) = expected_sha256(target) {
        let actual = hex(&Sha256::digest(&bytes));
        if actual != expected {
            return Err("校验 Node 运行时失败：文件摘要不匹配".into());
        }
    }
    let dir = node_dir(config_dir);
    let dest = dir.join(node_exe_name());
    let extract_to = dest.clone();
    tokio::task::spawn_blocking(move || extract_node(&bytes, &dir, &extract_to))
        .await
        .map_err(|err| format!("解压 Node 运行时失败：{err}"))??;
    Ok(dest)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn extract_node(zip_bytes: &[u8], dir: &Path, dest: &Path) -> Result<(), String> {
    use std::io::{Cursor, Read};

    fs::create_dir_all(dir).map_err(|err| format!("创建 Node 运行时目录失败：{err}"))?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|err| format!("解压 Node 运行时失败：{err}"))?;
    let exe_name = node_exe_name();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("解压 Node 运行时失败：{err}"))?;
        let Some(name) = entry.enclosed_name().map(|path| path.to_path_buf()) else {
            continue;
        };
        let is_exe = name.file_name().and_then(|part| part.to_str()) == Some(exe_name)
            && name.components().count() <= 2;
        if !is_exe {
            continue;
        }
        let tmp = dest.with_extension("download");
        let mut out =
            fs::File::create(&tmp).map_err(|err| format!("写入 Node 运行时失败：{err}"))?;
        let mut buffer = Vec::new();
        entry
            .read_to_end(&mut buffer)
            .map_err(|err| format!("解压 Node 运行时失败：{err}"))?;
        out.write_all(&buffer)
            .map_err(|err| format!("写入 Node 运行时失败：{err}"))?;
        out.flush()
            .map_err(|err| format!("写入 Node 运行时失败：{err}"))?;
        drop(out);
        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        fs::rename(&tmp, dest).map_err(|err| format!("写入 Node 运行时失败：{err}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dest, fs::Permissions::from_mode(0o755));
        }
        return Ok(());
    }
    Err("解压 Node 运行时失败：压缩包中没有 node 可执行文件".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_and_sums_are_known_for_supported_platforms() {
        let target = target().expect("platform supported");
        assert!(!target.is_empty());
        assert!(expected_sha256(target).is_some());
    }

    #[test]
    fn env_override_is_used_when_it_points_at_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("node.exe");
        fs::write(&fake, b"x").unwrap();
        std::env::set_var("AGENTX_NODE", &fake);
        assert_eq!(cached_node(dir.path()).as_deref(), Some(fake.as_path()));
        std::env::remove_var("AGENTX_NODE");
    }
}
