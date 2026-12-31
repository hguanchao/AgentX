//! Client for Magpie's provider-plugin host (`host.js`).
//!
//! The host is a Node process speaking newline-delimited JSON on
//! stdin/stdout: `{id, method, params}` in, `{id, result}` or `{id, error}`
//! out. Streaming `fetch` calls answer with `{id, event: "head", status,
//! headers}`, any number of `{id, event: "chunk", data}` (base64) and
//! finally `{id, result: null}`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

/// One message of a streaming host fetch.
#[derive(Debug, Clone)]
pub enum HostMessage {
    Head {
        status: u16,
        headers: HashMap<String, String>,
    },
    Chunk(Vec<u8>),
    Done,
    Error(String),
}

pub type HostEventCallback = Arc<dyn Fn(&Value) + Send + Sync>;

struct Inner {
    stdin: AsyncMutex<ChildStdin>,
    child: AsyncMutex<Option<Child>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    streams: Mutex<HashMap<u64, mpsc::UnboundedSender<HostMessage>>>,
    on_event: Option<HostEventCallback>,
    next_id: AtomicU64,
    alive: AtomicBool,
}

/// Handle to one running provider-plugin host process.
#[derive(Clone)]
pub struct ProviderHost {
    inner: Arc<Inner>,
}

impl ProviderHost {
    /// Spawns `node --import <shim_url> <host_js>` with `cwd` as the
    /// host's working directory and data directory.
    pub fn spawn(
        node: &Path,
        host_js: &Path,
        shim_js: &Path,
        cwd: &Path,
        on_event: Option<HostEventCallback>,
    ) -> Result<ProviderHost, String> {
        let shim_url = file_url(shim_js);
        let mut command = Command::new(node);
        command
            .arg("--import")
            .arg(shim_url)
            .arg(host_js)
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        // Do not hand unrelated secrets in AntX's environment to the plugin
        // host. Only the variables Node and the built-in auth adapters need
        // to locate the OS profile and temporary files are passed through.
        command.env_clear();
        #[cfg(windows)]
        let allowed = [
            "SYSTEMROOT",
            "WINDIR",
            "PATH",
            "PATHEXT",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMDATA",
            "HOMEDRIVE",
            "HOMEPATH",
            "COMSPEC",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ];
        #[cfg(not(windows))]
        let allowed = [
            "PATH",
            "HOME",
            "TMPDIR",
            "TMP",
            "TEMP",
            "LANG",
            "LC_ALL",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_DATA_HOME",
        ];
        for name in allowed {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW: the host is a background helper.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .spawn()
            .map_err(|err| format!("启动插件宿主失败：{err}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "启动插件宿主失败：缺少标准输入".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "启动插件宿主失败：缺少标准输出".to_string())?;
        let stderr = child.stderr.take();
        let inner = Arc::new(Inner {
            stdin: AsyncMutex::new(stdin),
            child: AsyncMutex::new(Some(child)),
            pending: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            on_event,
            next_id: AtomicU64::new(1),
            alive: AtomicBool::new(true),
        });
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim();
                    if !line.is_empty() {
                        tracing::debug!(target: "antx_plugins::provider_host", "{line}");
                    }
                }
            });
        }
        let reader_inner = Arc::clone(&inner);
        tokio::spawn(async move { read_loop(reader_inner, stdout).await });
        Ok(ProviderHost { inner })
    }

    pub fn is_alive(&self) -> bool {
        self.inner.alive.load(Ordering::SeqCst)
    }

    async fn write_line(&self, value: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(value)
            .map_err(|err| format!("序列化插件宿主请求失败：{err}"))?;
        line.push('\n');
        let mut stdin = self.inner.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|err| format!("写入插件宿主失败：{err}"))?;
        stdin
            .flush()
            .await
            .map_err(|err| format!("写入插件宿主失败：{err}"))?;
        Ok(())
    }

    /// Sends a request and waits for its result.
    pub async fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        if !self.is_alive() {
            return Err("插件宿主未运行".into());
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().unwrap().insert(id, tx);
        if let Err(err) = self
            .write_line(&json!({ "id": id, "method": method, "params": params }))
            .await
        {
            self.inner.pending.lock().unwrap().remove(&id);
            return Err(err);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("插件宿主已退出".into()),
            Err(_) => {
                self.inner.pending.lock().unwrap().remove(&id);
                Err(format!("调用插件宿主超时（{method}）"))
            }
        }
    }

    /// Starts a streaming `fetch` RPC, returning the id used for
    /// `abort`/`credit` and the channel of head/chunk/done messages.
    pub async fn fetch(
        &self,
        params: Value,
    ) -> Result<(u64, mpsc::UnboundedReceiver<HostMessage>), String> {
        if !self.is_alive() {
            return Err("插件宿主未运行".into());
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::unbounded_channel();
        self.inner.streams.lock().unwrap().insert(id, tx);
        if let Err(err) = self
            .write_line(&json!({ "id": id, "method": "fetch", "params": params }))
            .await
        {
            self.inner.streams.lock().unwrap().remove(&id);
            return Err(err);
        }
        Ok((id, rx))
    }

    pub async fn abort(&self, id: u64) {
        let _ = self
            .write_line(&json!({ "method": "abort", "params": { "id": id } }))
            .await;
    }

    pub async fn credit(&self, id: u64, bytes: u64) {
        let _ = self
            .write_line(&json!({ "method": "credit", "params": { "id": id, "n": bytes } }))
            .await;
    }

    /// Terminates the host process.
    pub async fn stop(&self) {
        self.inner.alive.store(false, Ordering::SeqCst);
        if let Some(mut child) = self.inner.child.lock().await.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

/// Converts a filesystem path into a `file:///` URL for Node's ESM loader.
fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let path = if raw.starts_with('/') {
        raw
    } else {
        format!("/{raw}")
    };
    let mut encoded = String::with_capacity(path.len() + 8);
    for byte in path.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~');
        if keep {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    format!("file://{encoded}")
}

async fn read_loop(inner: Arc<Inner>, stdout: ChildStdout) {
    let mut lines = BufReader::new(stdout).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let Ok(message) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(id) = message.get("id").and_then(Value::as_u64) else {
                    if let Some(event) = message.get("event").and_then(Value::as_str) {
                        tracing::debug!(target: "antx_plugins::provider_host", "event {event}");
                    }
                    if let Some(on_event) = inner.on_event.as_ref() {
                        on_event(&message);
                    }
                    continue;
                };
                let stream = inner.streams.lock().unwrap().get(&id).cloned();
                if let Some(tx) = stream {
                    if let Some(event) = message.get("event").and_then(Value::as_str) {
                        match event {
                            "head" => {
                                let status = message
                                    .get("status")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(200) as u16;
                                let headers = message
                                    .get("headers")
                                    .and_then(Value::as_object)
                                    .map(|map| {
                                        map.iter()
                                            .filter_map(|(name, value)| {
                                                value
                                                    .as_str()
                                                    .map(|text| (name.clone(), text.to_string()))
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                let _ = tx.send(HostMessage::Head { status, headers });
                            }
                            "chunk" => {
                                if let Some(data) = message.get("data").and_then(Value::as_str) {
                                    if let Ok(bytes) =
                                        base64::engine::general_purpose::STANDARD.decode(data)
                                    {
                                        let _ = tx.send(HostMessage::Chunk(bytes));
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("插件请求失败")
                            .to_string();
                        let _ = tx.send(HostMessage::Error(text));
                        inner.streams.lock().unwrap().remove(&id);
                    } else {
                        let _ = tx.send(HostMessage::Done);
                        inner.streams.lock().unwrap().remove(&id);
                    }
                    continue;
                }
                if let Some(tx) = inner.pending.lock().unwrap().remove(&id) {
                    if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("插件宿主返回错误")
                            .to_string();
                        let _ = tx.send(Err(text));
                    } else {
                        let _ = tx.send(Ok(message.get("result").cloned().unwrap_or(Value::Null)));
                    }
                }
            }
            _ => break,
        }
    }
    inner.alive.store(false, Ordering::SeqCst);
    let pending: Vec<_> = inner.pending.lock().unwrap().drain().collect();
    for (_, tx) in pending {
        let _ = tx.send(Err("插件宿主已退出".into()));
    }
    let streams: Vec<_> = inner.streams.lock().unwrap().drain().collect();
    for (_, tx) in streams {
        let _ = tx.send(HostMessage::Error("插件宿主已退出".into()));
    }
}
