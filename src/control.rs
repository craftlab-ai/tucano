//! Local loopback RPC server for live remote control of a running Tucano window.
//!
//! Binds `127.0.0.1:0` with a per-session random token persisted to
//! `%APPDATA%\Tucano\control.json`, allowing the `tucano-mcp` stdio server to
//! inspect and control the open GUI instance safely over localhost.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::futures::SinkExt;
use iced::Subscription;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Semaphore};

pub const MAX_RPC_LINE: usize = 1024 * 1024;
const MAX_CONCURRENT_CONNECTIONS: usize = 16;
const REQUEST_QUEUE_CAPACITY: usize = 64;
const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlEndpoint {
    pub port: u16,
    pub pid: u32,
    pub token: String,
}

#[derive(Debug)]
pub struct ControlRequest {
    pub method: String,
    pub params: Value,
    pub reply_tx: oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone)]
pub enum ControlEvent {
    Request(Arc<Mutex<Option<ControlRequest>>>),
}

impl std::fmt::Debug for ControlEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Request(_) => f.write_str("ControlEvent::Request(..)"),
        }
    }
}

struct ControlFileGuard {
    path: PathBuf,
    pid: u32,
    token: String,
    accept_task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ControlFileGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.accept_task.take() {
            handle.abort();
        }
        remove_endpoint_if_matches(&self.path, self.pid, &self.token);
    }
}

pub fn remove_endpoint_if_matches(path: &Path, pid: u32, token: &str) {
    if let Ok(existing) = load_endpoint_from(path) {
        if existing.pid == pid && constant_time_eq(&existing.token, token) {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn default_control_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("Tucano").join("control.json");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".tucano").join("control.json");
    }
    PathBuf::from("control.json")
}

#[cfg(target_os = "windows")]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    let len = u32::try_from(buf.len()).map_err(|_| "Buffer aleatório muito grande.".to_string())?;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("BCryptGenRandom falhou com NTSTATUS 0x{:08x}", status))
    }
}

#[cfg(not(target_os = "windows"))]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    let mut f = File::open("/dev/urandom")
        .map_err(|e| format!("Falha ao abrir /dev/urandom: {}", e))?;
    f.read_exact(buf)
        .map_err(|e| format!("Falha ao ler /dev/urandom: {}", e))
}

pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    fill_os_random(&mut bytes).expect("CSPRNG do sistema operacional indisponível");
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    format!("tucano-{}", hex)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn save_endpoint_to(path: &Path, ep: &ControlEndpoint) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Falha ao criar diretório de controle: {}", e))?;
    }
    let body = serde_json::to_string_pretty(&json!({
        "port": ep.port,
        "pid": ep.pid,
        "token": ep.token,
    }))
    .map_err(|e| format!("Falha ao serializar control.json: {}", e))?;

    let tmp_name = format!("control.{}.tmp", std::process::id());
    let tmp_path = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };

    {
        let mut f = File::create(&tmp_path)
            .map_err(|e| format!("Falha ao criar '{}': {}", tmp_path.display(), e))?;
        if let Err(e) = f.write_all(body.as_bytes()).and_then(|()| f.flush()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Falha ao gravar '{}': {}", tmp_path.display(), e));
        }
        let _ = f.sync_all();
    }

    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao mover '{}' para '{}': {}",
                tmp_path.display(),
                path.display(),
                e
            ));
        }
    }
    Ok(())
}

#[allow(dead_code)]
pub fn load_endpoint_from(path: &Path) -> Result<ControlEndpoint, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Tucano não parece estar aberto ({}): {}", path.display(), e))?;
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("control.json inválido: {}", e))?;
    let port = val
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .ok_or_else(|| "Campo 'port' ausente em control.json".to_string())?;
    let pid = val
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .unwrap_or(0);
    let token = val
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Campo 'token' ausente em control.json".to_string())?
        .to_string();
    Ok(ControlEndpoint { port, pid, token })
}

pub fn subscription() -> Subscription<ControlEvent> {
    Subscription::run(control_stream)
}

fn control_stream() -> impl iced::futures::Stream<Item = ControlEvent> {
    iced::stream::channel(64, |mut out| async move {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let token = generate_session_token();
        let endpoint = ControlEndpoint {
            port: addr.port(),
            pid: std::process::id(),
            token: token.clone(),
        };
        let control_path = default_control_path();
        let _ = save_endpoint_to(&control_path, &endpoint);

        let (req_tx, mut req_rx) = mpsc::channel::<ControlRequest>(REQUEST_QUEUE_CAPACITY);
        let accept_token = Arc::new(token.clone());
        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    break;
                };
                let Ok(permit) = Arc::clone(&sem).try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let tx = req_tx.clone();
                let tok = Arc::clone(&accept_token);
                tokio::spawn(async move {
                    let _permit = permit;
                    handle_client(stream, tx, &tok).await;
                });
            }
        });

        let _guard = ControlFileGuard {
            path: control_path,
            pid: endpoint.pid,
            token,
            accept_task: Some(accept_task),
        };

        while let Some(req) = req_rx.recv().await {
            let wrapped = ControlEvent::Request(Arc::new(Mutex::new(Some(req))));
            if out.send(wrapped).await.is_err() {
                break;
            }
        }
    })
}

/// Reads a single `\n`-terminated line up to `max_bytes` bytes (excluding line terminator).
/// Rejects oversized lines without unbounded allocation.
pub async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, String> {
    let mut buf = Vec::new();
    loop {
        let chunk = reader
            .fill_buf()
            .await
            .map_err(|e| format!("Falha ao ler linha RPC: {}", e))?;
        if chunk.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if buf.len().saturating_add(pos) > max_bytes {
                reader.consume(pos + 1);
                return Err(format!("Linha RPC excede o limite de {} bytes.", max_bytes));
            }
            buf.extend_from_slice(&chunk[..pos]);
            reader.consume(pos + 1);
            break;
        }
        let avail = chunk.len();
        if buf.len().saturating_add(avail) > max_bytes {
            reader.consume(avail);
            return Err(format!("Linha RPC excede o limite de {} bytes.", max_bytes));
        }
        buf.extend_from_slice(chunk);
        reader.consume(avail);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| "Linha RPC contém UTF-8 inválido.".to_string())
}

async fn handle_client(
    stream: TcpStream,
    req_tx: mpsc::Sender<ControlRequest>,
    expected_token: &str,
) {
    let (reader, mut writer) = stream.into_split();
    let mut buf_reader = BufReader::new(reader);

    loop {
        let read_res =
            tokio::time::timeout(CLIENT_IDLE_TIMEOUT, read_bounded_line(&mut buf_reader, MAX_RPC_LINE))
                .await;
        let line = match read_res {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(err)) => {
                let response = json!({ "ok": false, "error": err });
                if let Ok(mut serialized) = serde_json::to_string(&response) {
                    serialized.push('\n');
                    let _ = writer.write_all(serialized.as_bytes()).await;
                    let _ = writer.flush().await;
                }
                break;
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = process_rpc_line(trimmed, &req_tx, expected_token).await;
        if let Ok(mut serialized) = serde_json::to_string(&response) {
            serialized.push('\n');
            if writer.write_all(serialized.as_bytes()).await.is_err() {
                break;
            }
            let _ = writer.flush().await;
        }
    }
}

async fn process_rpc_line(
    line: &str,
    req_tx: &mpsc::Sender<ControlRequest>,
    expected_token: &str,
) -> Value {
    let parsed: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({ "ok": false, "error": format!("JSON inválido: {}", e) }),
    };

    let provided = parsed.get("token").and_then(Value::as_str).unwrap_or("");
    if !constant_time_eq(provided, expected_token) {
        return json!({ "ok": false, "error": "Token de controle inválido." });
    }

    let Some(method) = parsed.get("method").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "Campo 'method' obrigatório." });
    };
    let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));

    let (reply_tx, reply_rx) = oneshot::channel();
    let req = ControlRequest {
        method: method.to_string(),
        params,
        reply_tx,
    };
    match req_tx.try_send(req) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            return json!({ "ok": false, "error": "Fila de controle cheia; tente novamente." });
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            return json!({ "ok": false, "error": "Janela do Tucano encerrada." });
        }
    }

    match tokio::time::timeout(Duration::from_secs(10), reply_rx).await {
        Ok(Ok(Ok(result))) => json!({ "ok": true, "result": result }),
        Ok(Ok(Err(err))) => json!({ "ok": false, "error": err }),
        Ok(Err(_)) => json!({ "ok": false, "error": "Tucano não respondeu à solicitação." }),
        Err(_) => json!({ "ok": false, "error": "Tempo esgotado aguardando resposta da UI do Tucano." }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("tucano-ctrl-test-{}", std::process::id()));
        let path = dir.join("control.json");
        let ep = ControlEndpoint {
            port: 49152,
            pid: 1234,
            token: "secret-token-123".into(),
        };
        save_endpoint_to(&path, &ep).expect("save endpoint");
        let loaded = load_endpoint_from(&path).expect("load endpoint");
        assert_eq!(loaded, ep);

        let tmp = dir.join(format!("control.{}.tmp", std::process::id()));
        assert!(!tmp.exists());

        // Drop guard removes file only when pid+token match.
        remove_endpoint_if_matches(&path, 9999, "secret-token-123");
        assert!(path.exists());
        remove_endpoint_if_matches(&path, 1234, "wrong");
        assert!(path.exists());
        remove_endpoint_if_matches(&path, 1234, "secret-token-123");
        assert!(!path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_token_uses_csprng_and_varies() {
        let t1 = generate_session_token();
        let t2 = generate_session_token();
        assert!(t1.starts_with("tucano-"));
        assert_eq!(t1.len(), "tucano-".len() + 64);
        assert_ne!(t1, t2);
    }

    #[tokio::test]
    async fn read_bounded_line_rejects_oversized_payload() {
        let oversized = vec![b'a'; 128];
        let mut cursor = BufReader::new(oversized.as_slice());
        let err = read_bounded_line(&mut cursor, 64)
            .await
            .expect_err("oversized line must be rejected");
        assert!(err.contains("limite"));

        let valid = b"hello\r\nworld\n";
        let mut cursor = BufReader::new(valid.as_slice());
        assert_eq!(
            read_bounded_line(&mut cursor, 64).await.unwrap(),
            Some("hello".into())
        );
        assert_eq!(
            read_bounded_line(&mut cursor, 64).await.unwrap(),
            Some("world".into())
        );
        assert_eq!(read_bounded_line(&mut cursor, 64).await.unwrap(), None);
    }

    #[tokio::test]
    async fn process_rpc_line_rejects_bad_token_and_forwards_valid() {
        let (tx, mut rx) = mpsc::channel(8);

        let bad = process_rpc_line(
            r#"{"token":"wrong","method":"status","params":{}}"#,
            &tx,
            "expected",
        )
        .await;
        assert_eq!(bad["ok"], Value::Bool(false));

        let responder = tokio::spawn(async move {
            let req = rx.recv().await.expect("receive request");
            assert_eq!(req.method, "status");
            let _ = req.reply_tx.send(Ok(json!({ "running": true })));
        });

        let ok = process_rpc_line(
            r#"{"token":"expected","method":"status","params":{}}"#,
            &tx,
            "expected",
        )
        .await;
        responder.await.unwrap();
        assert_eq!(ok["ok"], Value::Bool(true));
        assert_eq!(ok["result"]["running"], Value::Bool(true));
    }
}
