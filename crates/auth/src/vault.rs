//! Encrypted-at-rest credential vault.
//!
//! Account tokens are serialized as one JSON map and encrypted with AES-256-GCM
//! (via `ring`). The 256-bit key lives beside the encrypted file with restrictive
//! permissions; raw tokens never enter `config.json` or management API payloads.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::{AccountTokens, AuthError};

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedBlob {
    version: u8,
    nonce: String,
    ciphertext: String,
}

#[derive(Clone)]
pub struct CredentialVault {
    inner: Arc<VaultInner>,
}

struct VaultInner {
    path: PathBuf,
    key_path: PathBuf,
    cache: Mutex<Option<HashMap<String, AccountTokens>>>,
}

impl CredentialVault {
    pub fn new(path: PathBuf) -> Self {
        let key_path = path.with_extension("key");
        Self {
            inner: Arc::new(VaultInner {
                path,
                key_path,
                cache: Mutex::new(None),
            }),
        }
    }

    pub fn get(&self, id: &str) -> Result<Option<AccountTokens>, AuthError> {
        let mut cache = self
            .inner
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.ensure_loaded(&mut cache)?;
        Ok(cache.as_ref().and_then(|map| map.get(id).cloned()))
    }

    pub fn put(&self, id: &str, tokens: AccountTokens) -> Result<(), AuthError> {
        let mut cache = self
            .inner
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.ensure_loaded(&mut cache)?;
        let map = cache.as_mut().expect("vault cache initialized");
        map.insert(id.to_string(), tokens);
        self.write_map(map)
    }

    pub fn remove(&self, id: &str) -> Result<(), AuthError> {
        let mut cache = self
            .inner
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.ensure_loaded(&mut cache)?;
        let map = cache.as_mut().expect("vault cache initialized");
        if map.remove(id).is_none() {
            return Ok(());
        }
        self.write_map(map)
    }

    fn ensure_loaded(
        &self,
        cache: &mut Option<HashMap<String, AccountTokens>>,
    ) -> Result<(), AuthError> {
        if cache.is_none() {
            *cache = Some(self.read_map()?);
        }
        Ok(())
    }

    fn read_map(&self) -> Result<HashMap<String, AccountTokens>, AuthError> {
        let raw = match fs::read(&self.inner.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(HashMap::new());
            }
            Err(err) => {
                return Err(AuthError::Vault(format!(
                    "读取凭据文件失败（{}）：{err}",
                    self.inner.path.display()
                )));
            }
        };
        let blob: EncryptedBlob = serde_json::from_slice(&raw)
            .map_err(|err| AuthError::Vault(format!("凭据文件格式损坏：{err}")))?;
        if blob.version != 1 {
            return Err(AuthError::Vault(format!(
                "不支持的凭据文件版本 {}",
                blob.version
            )));
        }
        let key = self.read_key()?;
        let nonce_bytes = B64
            .decode(&blob.nonce)
            .map_err(|err| AuthError::Vault(format!("凭据 nonce 无法解码：{err}")))?;
        let nonce_array: [u8; NONCE_LEN] = nonce_bytes
            .try_into()
            .map_err(|_| AuthError::Vault("凭据 nonce 长度不正确".into()))?;
        let mut in_out = B64
            .decode(&blob.ciphertext)
            .map_err(|err| AuthError::Vault(format!("凭据密文无法解码：{err}")))?;
        let unbound = UnboundKey::new(&AES_256_GCM, &key)
            .map_err(|_| AuthError::Vault("凭据密钥无效".into()))?;
        let opening = LessSafeKey::new(unbound);
        let plain = opening
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_array),
                Aad::empty(),
                &mut in_out,
            )
            .map_err(|_| AuthError::Vault("凭据解密失败，密钥可能不匹配".into()))?;
        serde_json::from_slice::<HashMap<String, AccountTokens>>(plain)
            .map_err(|err| AuthError::Vault(format!("凭据内容无法解析：{err}")))
    }

    fn write_map(&self, map: &HashMap<String, AccountTokens>) -> Result<(), AuthError> {
        let plain = serde_json::to_vec(map)
            .map_err(|err| AuthError::Vault(format!("凭据序列化失败：{err}")))?;
        let key = self.load_or_create_key()?;
        let mut nonce_array = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce_array)
            .map_err(|_| AuthError::Vault("无法生成随机 nonce".into()))?;
        let unbound = UnboundKey::new(&AES_256_GCM, &key)
            .map_err(|_| AuthError::Vault("凭据密钥无效".into()))?;
        let sealing = LessSafeKey::new(unbound);
        let mut in_out = plain;
        sealing
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_array),
                Aad::empty(),
                &mut in_out,
            )
            .map_err(|_| AuthError::Vault("凭据加密失败".into()))?;
        let blob = EncryptedBlob {
            version: 1,
            nonce: B64.encode(nonce_array),
            ciphertext: B64.encode(in_out),
        };
        let bytes = serde_json::to_vec(&blob)
            .map_err(|err| AuthError::Vault(format!("凭据序列化失败：{err}")))?;
        write_private_file(&self.inner.path, &bytes)
    }

    fn read_key(&self) -> Result<[u8; KEY_LEN], AuthError> {
        let bytes = fs::read(&self.inner.key_path).map_err(|err| {
            AuthError::Vault(format!(
                "读取凭据密钥失败（{}）：{err}",
                self.inner.key_path.display()
            ))
        })?;
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| AuthError::Vault("凭据密钥长度不正确".into()))
    }

    fn load_or_create_key(&self) -> Result<[u8; KEY_LEN], AuthError> {
        match fs::read(&self.inner.key_path) {
            Ok(bytes) => bytes
                .as_slice()
                .try_into()
                .map_err(|_| AuthError::Vault("凭据密钥长度不正确".into())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let mut key = [0u8; KEY_LEN];
                SystemRandom::new()
                    .fill(&mut key)
                    .map_err(|_| AuthError::Vault("无法生成凭据密钥".into()))?;
                write_private_file(&self.inner.key_path, &key)?;
                Ok(key)
            }
            Err(err) => Err(AuthError::Vault(format!(
                "读取凭据密钥失败（{}）：{err}",
                self.inner.key_path.display()
            ))),
        }
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), AuthError> {
    let parent = path
        .parent()
        .ok_or_else(|| AuthError::Vault("凭据路径缺少父目录".into()))?;
    fs::create_dir_all(parent)
        .map_err(|err| AuthError::Vault(format!("创建凭据目录失败：{err}")))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".agentx-cred-{}-{stamp}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .map_err(|err| AuthError::Vault(format!("创建凭据临时文件失败：{err}")))?;
    if let Err(err) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&tmp);
        return Err(AuthError::Vault(format!("写入凭据失败：{err}")));
    }
    drop(file);
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(AuthError::Vault(format!("替换凭据文件失败：{err}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tokens() -> AccountTokens {
        AccountTokens {
            access_token: "access-secret-value".into(),
            refresh_token: "refresh-secret-value".into(),
            id_token: Some("id-secret".into()),
            account_id: Some("acct-1".into()),
            expires_at_ms: 1_900_000_000_000,
            plan: Some("max".into()),
            subscription_type: Some("max".into()),
        }
    }

    #[test]
    fn vault_encrypts_tokens_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("credentials.enc");
        let vault = CredentialVault::new(path.clone());
        vault.put("acct-1", sample_tokens()).unwrap();

        let raw = fs::read(&path).unwrap();
        let raw_text = String::from_utf8_lossy(&raw);
        assert!(!raw_text.contains("access-secret-value"));
        assert!(!raw_text.contains("refresh-secret-value"));
        assert!(!raw_text.contains("acct-1"));

        assert_eq!(vault.get("acct-1").unwrap(), Some(sample_tokens()));
        assert!(vault.get("missing").unwrap().is_none());
        vault.remove("acct-1").unwrap();
        assert!(vault.get("acct-1").unwrap().is_none());
    }

    #[test]
    fn reload_from_disk_uses_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("credentials.enc");
        let first = CredentialVault::new(path.clone());
        first.put("acct-1", sample_tokens()).unwrap();

        let second = CredentialVault::new(path);
        assert_eq!(second.get("acct-1").unwrap(), Some(sample_tokens()));
    }
}
