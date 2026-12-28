//! Local loopback RPC server for live remote control of a running Tucano window.
//!
//! Binds `127.0.0.1:0` with a per-session random token persisted to
//! `%APPDATA%\Tucano\control.json`, allowing the `tucano-mcp` stdio server to
//! inspect and control the open GUI instance safely over localhost.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use iced::futures::SinkExt;
use iced::Subscription;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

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

pub fn default_control_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("Tucano").join("control.json");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".tucano").join("control.json");
    }
    PathBuf::from("control.json")
}

pub fn generate_session_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let addr = (&nanos as *const u128) as usize as u128;
    let mixed = nanos ^ (pid << 64) ^ (addr.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    format!("tucano-{:032x}-{:08x}", mixed, std::process::id())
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

    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);

    {
        let mut f = File::create(&tmp_path)
            .map_err(|e| format!("Falha ao criar '{}': {}", tmp_path.display(), e))?;
        f.write_all(body.as_bytes())
            .and_then(|()| f.flush())
            .map_err(|e| format!("Falha ao gravar '{}': {}", tmp_path.display(), e))?;
    }

    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp_path, path)
            .map_err(|e| format!("Falha ao mover '{}' para '{}': {}", tmp_path.display(), path.display(), e))?;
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
        let _ = save_endpoint_to(&default_control_path(), &endpoint);

        let (req_tx, mut req_rx) = mpsc::unbounded_channel::<ControlRequest>();
        let accept_token = Arc::new(token);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    break;
                };
                let tx = req_tx.clone();
                let tok = Arc::clone(&accept_token);
                tokio::spawn(async move {
                    handle_client(stream, tx, &tok).await;
                });
            }
        });

        while let Some(req) = req_rx.recv().await {
            let wrapped = ControlEvent::Request(Arc::new(Mutex::new(Some(req))));
            if out.send(wrapped).await.is_err() {
                break;
            }
        }
    })
}

async fn handle_client(
    stream: TcpStream,
    req_tx: mpsc::UnboundedSender<ControlRequest>,
    expected_token: &str,
) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    while let Ok(Some(line)) = lines.next_line().await {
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
    req_tx: &mpsc::UnboundedSender<ControlRequest>,
    expected_token: &str,
) -> Value {
    let parsed: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({ "ok": false, "error": format!("JSON inválido: {}", e) }),
    };

    let provided = parsed.get("token").and_then(Value::as_str).unwrap_or("");
    if provided != expected_token {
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
    if req_tx.send(req).is_err() {
        return json!({ "ok": false, "error": "Janela do Tucano encerrada." });
    }

    match tokio::time::timeout(std::time::Duration::from_secs(10), reply_rx).await {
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
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn process_rpc_line_rejects_bad_token_and_forwards_valid() {
        let (tx, mut rx) = mpsc::unbounded_channel();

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
