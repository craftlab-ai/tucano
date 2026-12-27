//! Asynchronous Language Server Protocol (LSP) client over stdio with Content-Length framing.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use iced::futures::SinkExt;
use iced::Subscription;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspKind {
    RustAnalyzer,
    TypeScript,
    Python,
}

impl LspKind {
    pub const ALL: [LspKind; 3] = [Self::RustAnalyzer, Self::TypeScript, Self::Python];

    pub fn label(self) -> &'static str {
        match self {
            Self::RustAnalyzer => "rust-analyzer",
            Self::TypeScript => "typescript-language-server",
            Self::Python => "pyright-langserver",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

impl DiagSeverity {
    pub fn from_lsp(code: u64) -> Self {
        match code {
            1 => Self::Error,
            2 => Self::Warning,
            3 => Self::Info,
            _ => Self::Hint,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDiagnostic {
    pub severity: DiagSeverity,
    pub line: u32,
    pub col: u32,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspStatus {
    Starting,
    Ready,
    Unavailable,
    Error(String),
}

#[derive(Debug, Clone)]
pub enum LspCommand {
    DidOpen {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        language_id: String,
        version: i32,
        text: String,
    },
    DidChange {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        version: i32,
        text: String,
    },
    DidSave {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        text: String,
    },
    DidClose {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
    },
    ShutdownAll,
}

#[derive(Debug, Clone)]
pub enum LspEvent {
    Ready(mpsc::UnboundedSender<LspCommand>),
    ServerStatus {
        kind: LspKind,
        root: PathBuf,
        status: LspStatus,
    },
    Diagnostics {
        path: PathBuf,
        items: Vec<LspDiagnostic>,
    },
}

pub fn kind_for_path(path: &Path) -> Option<LspKind> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => Some(LspKind::RustAnalyzer),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => Some(LspKind::TypeScript),
        Some("py") => Some(LspKind::Python),
        _ => None,
    }
}

pub fn language_id_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => "rust",
        Some("ts") => "typescript",
        Some("tsx") => "typescriptreact",
        Some("js" | "mjs" | "cjs") => "javascript",
        Some("jsx") => "javascriptreact",
        Some("py") => "python",
        _ => "plaintext",
    }
}

pub fn find_lsp_binary(kind: LspKind) -> Option<(PathBuf, Vec<&'static str>)> {
    let (names, args): (&[&str], Vec<&'static str>) = match kind {
        LspKind::RustAnalyzer => (&["rust-analyzer.exe", "rust-analyzer"], vec![]),
        LspKind::TypeScript => (
            &[
                "typescript-language-server.cmd",
                "typescript-language-server.exe",
                "typescript-language-server",
            ],
            vec!["--stdio"],
        ),
        LspKind::Python => (
            &[
                "pyright-langserver.cmd",
                "pyright-langserver.exe",
                "pyright-langserver",
            ],
            vec!["--stdio"],
        ),
    };

    if kind == LspKind::RustAnalyzer {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let p = PathBuf::from(home).join(".cargo").join("bin").join("rust-analyzer.exe");
            if p.is_file() {
                return Some((p, args));
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some((candidate, args));
                }
            }
        }
    }
    None
}

pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let normalized = if raw.starts_with('/') {
        raw
    } else if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        let drive = (raw.as_bytes()[0] as char).to_ascii_uppercase();
        format!("/{}{}", drive, &raw[1..])
    } else {
        format!("/{}", raw)
    };
    let encoded = normalized
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23");
    format!("file://{}", encoded)
}

pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .strip_prefix("file:///")
        .or_else(|| uri.strip_prefix("file://"))?;
    let decoded = percent_decode(rest);
    #[cfg(target_os = "windows")]
    let normalized = decoded.replace('/', "\\");
    #[cfg(not(target_os = "windows"))]
    let normalized = if decoded.starts_with('/') {
        decoded
    } else {
        format!("/{}", decoded)
    };
    Some(PathBuf::from(normalized))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub async fn write_lsp_message<W: AsyncWrite + Unpin>(
    w: &mut W,
    msg: &Value,
) -> Result<(), String> {
    let body = serde_json::to_vec(msg).map_err(|e| format!("Falha ao serializar LSP: {}", e))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    w.write_all(header.as_bytes())
        .await
        .map_err(|e| format!("Falha ao escrever header LSP: {}", e))?;
    w.write_all(&body)
        .await
        .map_err(|e| format!("Falha ao escrever body LSP: {}", e))?;
    w.flush()
        .await
        .map_err(|e| format!("Falha ao flush LSP: {}", e))
}

pub async fn read_lsp_message<R: AsyncBufRead + Unpin>(
    r: &mut R,
) -> Result<Option<Value>, String> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();

    loop {
        line.clear();
        let n = r
            .read_line(&mut line)
            .await
            .map_err(|e| format!("Falha ao ler header LSP: {}", e))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = v.trim().parse::<usize>().ok();
            }
        }
    }

    let Some(len) = content_length else {
        return Err("Mensagem LSP sem header Content-Length.".into());
    };
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)
        .await
        .map_err(|e| format!("Falha ao ler body LSP ({} bytes): {}", len, e))?;
    let val = serde_json::from_slice::<Value>(&buf)
        .map_err(|e| format!("JSON LSP inválido: {}", e))?;
    Ok(Some(val))
}

pub fn parse_publish_diagnostics(params: &Value) -> Option<(PathBuf, Vec<LspDiagnostic>)> {
    let uri = params.get("uri").and_then(Value::as_str)?;
    let path = file_uri_to_path(uri)?;
    let raw_items = params
        .get("diagnostics")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let items = raw_items
        .into_iter()
        .filter_map(|d| {
            let message = d.get("message")?.as_str()?.trim().to_string();
            let sev_num = d.get("severity").and_then(Value::as_u64).unwrap_or(1);
            let start = d.get("range").and_then(|r| r.get("start"));
            let line = (start
                .and_then(|s| s.get("line"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(u32::MAX as u64 - 1) as u32)
                .saturating_add(1);
            let col = (start
                .and_then(|s| s.get("character"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(u32::MAX as u64 - 1) as u32)
                .saturating_add(1);
            let source = d.get("source").and_then(Value::as_str).map(str::to_string);
            Some(LspDiagnostic {
                severity: DiagSeverity::from_lsp(sev_num),
                line,
                col,
                message,
                source,
            })
        })
        .collect();

    Some((path, items))
}

pub fn subscription() -> Subscription<LspEvent> {
    Subscription::run(lsp_stream)
}

fn lsp_stream() -> impl iced::futures::Stream<Item = LspEvent> {
    iced::stream::channel(128, |mut out| async move {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<LspCommand>();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<LspEvent>();
        let _ = out.send(LspEvent::Ready(cmd_tx)).await;

        let mut workers: HashMap<(LspKind, PathBuf), mpsc::UnboundedSender<LspCommand>> =
            HashMap::new();

        loop {
            tokio::select! {
                ev = ev_rx.recv() => {
                    if let Some(e) = ev {
                        let _ = out.send(e).await;
                    }
                }
                cmd_opt = cmd_rx.recv() => {
                    let Some(cmd) = cmd_opt else {
                        break;
                    };
                    route_lsp_command(&mut workers, cmd, |kind, root| {
                        let (wtx, wrx) = mpsc::unbounded_channel();
                        tokio::spawn(run_lsp_worker(kind, root.clone(), wrx, ev_tx.clone()));
                        wtx
                    });
                }
            }
        }
    })
}

fn route_lsp_command<F>(
    workers: &mut HashMap<(LspKind, PathBuf), mpsc::UnboundedSender<LspCommand>>,
    cmd: LspCommand,
    mut spawn_worker: F,
) where
    F: FnMut(LspKind, &PathBuf) -> mpsc::UnboundedSender<LspCommand>,
{
    match &cmd {
        LspCommand::ShutdownAll => {
            workers.clear();
        }
        LspCommand::DidClose { root, kind, .. } => {
            let key = (*kind, root.clone());
            if let Some(tx) = workers.get(&key) {
                if tx.send(cmd).is_err() {
                    workers.remove(&key);
                }
            }
        }
        LspCommand::DidOpen { root, kind, .. }
        | LspCommand::DidChange { root, kind, .. }
        | LspCommand::DidSave { root, kind, .. } => {
            let key = (*kind, root.clone());
            let (kind, root) = (*kind, root.clone());
            if let Some(tx) = workers.get(&key) {
                match tx.send(cmd) {
                    Ok(()) => return,
                    Err(mpsc::error::SendError(unsent)) => {
                        workers.remove(&key);
                        let new_tx = spawn_worker(kind, &root);
                        let _ = new_tx.send(unsent);
                        workers.insert(key, new_tx);
                        return;
                    }
                }
            }
            let new_tx = spawn_worker(kind, &root);
            let _ = new_tx.send(cmd);
            workers.insert(key, new_tx);
        }
    }
}

async fn run_lsp_worker(
    kind: LspKind,
    root: PathBuf,
    mut cmd_rx: mpsc::UnboundedReceiver<LspCommand>,
    out: mpsc::UnboundedSender<LspEvent>,
) {
    let Some((bin, args)) = find_lsp_binary(kind) else {
        let _ = out.send(LspEvent::ServerStatus {
            kind,
            root,
            status: LspStatus::Unavailable,
        });
        return;
    };

    let _ = out.send(LspEvent::ServerStatus {
        kind,
        root: root.clone(),
        status: LspStatus::Starting,
    });

    let mut proc_cmd = tokio::process::Command::new(bin);
    proc_cmd
        .args(&args)
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    proc_cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match proc_cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = out.send(LspEvent::ServerStatus {
                kind,
                root,
                status: LspStatus::Error(format!("Falha ao iniciar {}: {}", kind.label(), e)),
            });
            return;
        }
    };

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        return;
    };
    let mut reader = BufReader::new(stdout);
    let root_uri = path_to_file_uri(&root);
    let root_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace");

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "processId": std::process::id(),
            "rootUri": root_uri,
            "workspaceFolders": [{ "uri": root_uri, "name": root_name }],
            "capabilities": {
                "textDocument": {
                    "publishDiagnostics": { "relatedInformation": true },
                    "synchronization": {
                        "didSave": true,
                        "dynamicRegistration": false
                    }
                }
            }
        }
    });

    if let Err(e) = write_lsp_message(&mut stdin, &init_req).await {
        let _ = child.kill().await;
        let _ = out.send(LspEvent::ServerStatus {
            kind,
            root,
            status: LspStatus::Error(e),
        });
        return;
    }

    run_lsp_loop(kind, root, &mut stdin, &mut reader, &mut cmd_rx, &out).await;

    let _ = child.kill().await;
}

async fn run_lsp_loop<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    kind: LspKind,
    root: PathBuf,
    stdin: &mut W,
    reader: &mut R,
    cmd_rx: &mut mpsc::UnboundedReceiver<LspCommand>,
    out: &mpsc::UnboundedSender<LspEvent>,
) {
    let mut initialized = false;
    let mut pre_init: VecDeque<LspCommand> = VecDeque::new();

    loop {
        tokio::select! {
            cmd_opt = cmd_rx.recv() => {
                let Some(c) = cmd_opt else {
                    break;
                };
                if !initialized {
                    pre_init.push_back(c);
                    continue;
                }
                if send_lsp_notification(stdin, c).await.is_err() {
                    break;
                }
            }
            msg_res = read_lsp_message(reader) => {
                match msg_res {
                    Ok(Some(msg)) => {
                        if let Some(id) = msg.get("id").cloned() {
                            if msg.get("method").is_some() {
                                // Server -> client request: reply gracefully with null so server never blocks.
                                let resp = json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null });
                                let _ = write_lsp_message(stdin, &resp).await;
                            } else if id.as_u64() == Some(1) && !initialized {
                                if let Some(err) = msg.get("error") {
                                    let err_msg = err
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("Erro ao inicializar LSP")
                                        .to_string();
                                    let _ = out.send(LspEvent::ServerStatus {
                                        kind,
                                        root: root.clone(),
                                        status: LspStatus::Error(err_msg),
                                    });
                                    break;
                                }
                                initialized = true;
                                let _ = write_lsp_message(stdin, &json!({
                                    "jsonrpc": "2.0",
                                    "method": "initialized",
                                    "params": {}
                                })).await;
                                let _ = out.send(LspEvent::ServerStatus {
                                    kind,
                                    root: root.clone(),
                                    status: LspStatus::Ready,
                                });
                                while let Some(queued) = pre_init.pop_front() {
                                    if send_lsp_notification(stdin, queued).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            continue;
                        }
                        if msg.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics") {
                            if let Some(params) = msg.get("params") {
                                if let Some((path, items)) = parse_publish_diagnostics(params) {
                                    let _ = out.send(LspEvent::Diagnostics { path, items });
                                }
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let _ = out.send(LspEvent::ServerStatus {
                            kind,
                            root: root.clone(),
                            status: LspStatus::Error(e),
                        });
                        break;
                    }
                }
            }
        }
    }
}

async fn send_lsp_notification<W: AsyncWrite + Unpin>(
    stdin: &mut W,
    cmd: LspCommand,
) -> Result<(), String> {
    match cmd {
        LspCommand::DidOpen {
            path,
            language_id,
            version,
            text,
            ..
        } => {
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didOpen",
                    "params": {
                        "textDocument": {
                            "uri": path_to_file_uri(&path),
                            "languageId": language_id,
                            "version": version,
                            "text": text
                        }
                    }
                }),
            )
            .await
        }
        LspCommand::DidChange {
            path,
            version,
            text,
            ..
        } => {
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didChange",
                    "params": {
                        "textDocument": {
                            "uri": path_to_file_uri(&path),
                            "version": version
                        },
                        "contentChanges": [{ "text": text }]
                    }
                }),
            )
            .await
        }
        LspCommand::DidSave { path, text, .. } => {
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didSave",
                    "params": {
                        "textDocument": {
                            "uri": path_to_file_uri(&path)
                        },
                        "text": text
                    }
                }),
            )
            .await
        }
        LspCommand::DidClose { path, .. } => {
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/didClose",
                    "params": {
                        "textDocument": {
                            "uri": path_to_file_uri(&path)
                        }
                    }
                }),
            )
            .await
        }
        LspCommand::ShutdownAll => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lsp_framing_handles_utf8_and_multiple_messages() {
        let mut wire = Vec::new();
        let m1 = json!({ "jsonrpc": "2.0", "method": "ping", "params": { "msg": "ação rápida" } });
        let m2 = json!({ "jsonrpc": "2.0", "id": 7, "result": { "ok": true } });
        write_lsp_message(&mut wire, &m1).await.unwrap();
        write_lsp_message(&mut wire, &m2).await.unwrap();

        let mut reader = BufReader::new(std::io::Cursor::new(wire));
        assert_eq!(read_lsp_message(&mut reader).await.unwrap(), Some(m1));
        assert_eq!(read_lsp_message(&mut reader).await.unwrap(), Some(m2));
        assert_eq!(read_lsp_message(&mut reader).await.unwrap(), None);
    }

    #[test]
    fn parses_file_uri_and_diagnostics() {
        let params = json!({
            "uri": "file:///C:/Users/Dev/My%20App/src/main.rs",
            "diagnostics": [
                {
                    "range": { "start": { "line": 4, "character": 8 } },
                    "severity": 1,
                    "source": "rustc",
                    "message": "expected `;`"
                },
                {
                    "range": { "start": { "line": 10, "character": 2 } },
                    "severity": 2,
                    "message": "unused variable"
                }
            ]
        });
        let (path, items) = parse_publish_diagnostics(&params).unwrap();
        assert!(path.to_string_lossy().contains("My App"));
        assert!(path.to_string_lossy().ends_with("main.rs"));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].severity, DiagSeverity::Error);
        assert_eq!(items[0].line, 5);
        assert_eq!(items[0].col, 9);
        assert_eq!(items[0].source.as_deref(), Some("rustc"));
        assert_eq!(items[1].severity, DiagSeverity::Warning);
    }

    #[test]
    fn round_trips_path_to_uri() {
        let p = Path::new(r"c:\repo\src\lib.rs");
        let uri = path_to_file_uri(p);
        assert_eq!(uri, "file:///C:/repo/src/lib.rs");
        let back = file_uri_to_path(&uri).unwrap();
        assert!(back.to_string_lossy().to_ascii_lowercase().ends_with("lib.rs"));
    }

    #[test]
    fn parse_publish_diagnostics_saturates_u32_max() {
        let params = json!({
            "uri": "file:///C:/repo/src/main.rs",
            "diagnostics": [
                {
                    "range": { "start": { "line": u32::MAX as u64, "character": u32::MAX as u64 + 5 } },
                    "severity": 1,
                    "message": "eof sentinel"
                }
            ]
        });
        let (_path, items) = parse_publish_diagnostics(&params).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, u32::MAX);
        assert_eq!(items[0].col, u32::MAX);
    }

    #[test]
    fn lsp_routing_ignores_missing_did_close_and_respawns_dead_worker() {
        let mut workers = HashMap::new();
        let root = PathBuf::from(r"C:\repo");
        let file = root.join("src/main.rs");
        let mut spawned_rxs: Vec<mpsc::UnboundedReceiver<LspCommand>> = Vec::new();

        // DidClose on absent worker must NOT spawn.
        route_lsp_command(
            &mut workers,
            LspCommand::DidClose {
                root: root.clone(),
                kind: LspKind::RustAnalyzer,
                path: file.clone(),
            },
            |_k, _r| unreachable!("must not spawn on DidClose"),
        );
        assert!(workers.is_empty());

        // DidOpen spawns a worker.
        route_lsp_command(
            &mut workers,
            LspCommand::DidOpen {
                root: root.clone(),
                kind: LspKind::RustAnalyzer,
                path: file.clone(),
                language_id: "rust".into(),
                version: 1,
                text: "fn main() {}".into(),
            },
            |_k, _r| {
                let (tx, rx) = mpsc::unbounded_channel();
                spawned_rxs.push(rx);
                tx
            },
        );
        assert_eq!(spawned_rxs.len(), 1);
        assert!(matches!(spawned_rxs[0].try_recv(), Ok(LspCommand::DidOpen { .. })));

        // Simulate worker crash by dropping its receiver; next DidSave respawns and delivers cmd.
        spawned_rxs.clear();
        route_lsp_command(
            &mut workers,
            LspCommand::DidSave {
                root: root.clone(),
                kind: LspKind::RustAnalyzer,
                path: file,
                text: "fn main() { let _ = 1; }".into(),
            },
            |_k, _r| {
                let (tx, rx) = mpsc::unbounded_channel();
                spawned_rxs.push(rx);
                tx
            },
        );
        assert_eq!(spawned_rxs.len(), 1);
        assert!(matches!(spawned_rxs[0].try_recv(), Ok(LspCommand::DidSave { .. })));
    }

    #[tokio::test]
    async fn lsp_initialize_error_emits_error_status_and_exits() {
        let mut wire = Vec::new();
        let err_resp = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32602, "message": "bad rootUri" }
        });
        write_lsp_message(&mut wire, &err_resp).await.unwrap();

        let mut reader = BufReader::new(std::io::Cursor::new(wire));
        let mut sink = Vec::new();
        let (_cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

        run_lsp_loop(
            LspKind::RustAnalyzer,
            PathBuf::from(r"C:\repo"),
            &mut sink,
            &mut reader,
            &mut cmd_rx,
            &ev_tx,
        )
        .await;

        match ev_rx.try_recv().unwrap() {
            LspEvent::ServerStatus { status, .. } => {
                assert_eq!(status, LspStatus::Error("bad rootUri".into()));
            }
            other => panic!("unexpected {:?}", other),
        }
        assert!(ev_rx.try_recv().is_err());
    }
}
