//! Bundled models.dev catalog.
//!
//! Mirrors Magpie's offline models.dev snapshot so the provider host and the
//! desktop UI have a primary model directory even when models.dev is
//! unreachable. The provider host reads the unpacked JSON file by path.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;

const BUNDLED_GZ: &[u8] = include_bytes!("../assets/models-dev/api.json.gz");

/// Ensures the unpacked models.dev catalog exists in the provider host
/// directory and returns its path. An existing non-empty file is kept, so a
/// newer synced catalog is not overwritten on restart.
pub fn ensure_catalog(dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| format!("创建 models.dev 目录失败：{err}"))?;
    let path = dir.join("models.dev.json");
    let needs_write = fs::metadata(&path)
        .map(|meta| meta.len() == 0)
        .unwrap_or(true);
    if needs_write {
        let mut decoder = GzDecoder::new(BUNDLED_GZ);
        let mut json = Vec::new();
        decoder
            .read_to_end(&mut json)
            .map_err(|err| format!("解压内置 models.dev 目录失败：{err}"))?;
        let tmp = dir.join("models.dev.json.tmp");
        fs::write(&tmp, &json).map_err(|err| format!("写入 models.dev 目录失败：{err}"))?;
        if let Err(err) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入 models.dev 目录失败：{err}"));
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_bundled_catalog_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = ensure_catalog(dir.path()).unwrap();
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("\"providers\"") || body.contains("\"anthropic\""));
        let before = fs::metadata(&path).unwrap().len();
        let again = ensure_catalog(dir.path()).unwrap();
        assert_eq!(again, path);
        assert_eq!(fs::metadata(&again).unwrap().len(), before);
    }
}
