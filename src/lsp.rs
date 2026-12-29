//! Asynchronous Language Server Protocol (LSP) client over stdio with Content-Length framing.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use iced::futures::SinkExt;
use iced::Subscription;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

const MAX_LSP_CONTENT_LENGTH: usize = 16 * 1024 * 1024;
const MAX_LSP_HEADER_LINES: usize = 64;
const MAX_LSP_HEADER_LINE_BYTES: usize = 8192;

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
pub struct LspLocation {
    pub path: PathBuf,
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspCompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspTextEdit {
    pub start_line: u32,
    pub start_char: u32,
    pub end_line: u32,
    pub end_char: u32,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspFileTextEdit {
    pub path: PathBuf,
    pub edits: Vec<LspTextEdit>,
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
    Definition {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        line: u32,
        character: u32,
    },
    Hover {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        line: u32,
        character: u32,
    },
    Completion {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        line: u32,
        character: u32,
    },
    Rename {
        root: PathBuf,
        kind: LspKind,
        path: PathBuf,
        line: u32,
        character: u32,
        new_name: String,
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
    DefinitionResult {
        locations: Vec<LspLocation>,
    },
    HoverResult {
        markdown: String,
    },
    CompletionResult {
        items: Vec<LspCompletionItem>,
    },
    RenameResult {
        edits: Vec<LspFileTextEdit>,
    },
    RequestError(String),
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

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, String> {
    out.clear();
    loop {
        let chunk = r
            .fill_buf()
            .await
            .map_err(|e| format!("Falha ao ler header LSP: {}", e))?;
        if chunk.is_empty() {
            return Ok(out.len());
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len() + take > max_bytes {
                r.consume(take);
                return Err(format!(
                    "Linha de header LSP excede o limite ({} bytes).",
                    max_bytes
                ));
            }
            out.extend_from_slice(&chunk[..take]);
            r.consume(take);
            return Ok(out.len());
        }
        let len = chunk.len();
        if out.len() + len > max_bytes {
            return Err(format!(
                "Linha de header LSP excede o limite ({} bytes).",
                max_bytes
            ));
        }
        out.extend_from_slice(chunk);
        r.consume(len);
    }
}

pub async fn read_lsp_message<R: AsyncBufRead + Unpin>(
    r: &mut R,
) -> Result<Option<Value>, String> {
    let mut content_length: Option<usize> = None;
    let mut line_buf = Vec::new();
    let mut header_lines = 0usize;

    loop {
        header_lines += 1;
        if header_lines > MAX_LSP_HEADER_LINES {
            return Err(format!(
                "Excesso de linhas de header LSP (limite {}).",
                MAX_LSP_HEADER_LINES
            ));
        }
        let n = read_bounded_line(r, &mut line_buf, MAX_LSP_HEADER_LINE_BYTES).await?;
        if n == 0 {
            return Ok(None);
        }
        let line = std::str::from_utf8(&line_buf)
            .map_err(|_| "Header LSP contém UTF-8 inválido.".to_string())?;
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                let parsed = v
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "Header Content-Length LSP inválido.".to_string())?;
                if parsed > MAX_LSP_CONTENT_LENGTH as u64 {
                    return Err(format!(
                        "Content-Length LSP excede o limite ({} > {} bytes).",
                        parsed, MAX_LSP_CONTENT_LENGTH
                    ));
                }
                content_length = Some(parsed as usize);
            }
        }
    }

    let Some(len) = content_length else {
        return Err("Mensagem LSP sem header Content-Length.".into());
    };
    if len > MAX_LSP_CONTENT_LENGTH {
        return Err(format!(
            "Content-Length LSP excede o limite ({} > {} bytes).",
            len, MAX_LSP_CONTENT_LENGTH
        ));
    }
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
            for (_, tx) in workers.drain() {
                let _ = tx.send(LspCommand::ShutdownAll);
            }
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
        | LspCommand::DidSave { root, kind, .. }
        | LspCommand::Definition { root, kind, .. }
        | LspCommand::Hover { root, kind, .. }
        | LspCommand::Completion { root, kind, .. }
        | LspCommand::Rename { root, kind, .. } => {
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
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::process_host::apply_no_window(&mut proc_cmd);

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
    let _job = child.id().and_then(crate::process_host::attach_child_pid);
    let stderr_ring = child
        .stderr
        .take()
        .map(crate::process_host::spawn_stderr_reader);

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        let _ = child.wait().await;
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
        let _ = child.wait().await;
        let tail = stderr_ring
            .as_ref()
            .map(|r| r.snapshot())
            .unwrap_or_default();
        let msg = if tail.trim().is_empty() {
            e
        } else {
            format!("{}\n{}", e, tail.trim())
        };
        let _ = out.send(LspEvent::ServerStatus {
            kind,
            root,
            status: LspStatus::Error(msg),
        });
        return;
    }

    let exit_state =
        run_lsp_loop(kind, root.clone(), &mut stdin, &mut reader, &mut cmd_rx, &out).await;

    let exit_status = match tokio::time::timeout(std::time::Duration::from_millis(200), child.wait()).await {
        Ok(Ok(status)) => Some(status),
        Ok(Err(_)) => None,
        Err(_) => {
            let _ = child.kill().await;
            child.wait().await.ok()
        }
    };

    if let LspLoopExit::Disconnected(reason) = exit_state {
        let tail = stderr_ring
            .as_ref()
            .map(|r| r.snapshot())
            .unwrap_or_default();
        let mut msg = match exit_status {
            Some(status) => format!("{} (status: {})", reason, status),
            None => reason,
        };
        if !tail.trim().is_empty() {
            msg.push('\n');
            msg.push_str(tail.trim());
        }
        let _ = out.send(LspEvent::ServerStatus {
            kind,
            root,
            status: LspStatus::Error(msg),
        });
    }
    drop(_job);
}

async fn graceful_lsp_shutdown<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    stdin: &mut W,
    reader: &mut R,
    shutdown_id: u64,
) {
    let req = json!({
        "jsonrpc": "2.0",
        "id": shutdown_id,
        "method": "shutdown",
        "params": Value::Null
    });
    if write_lsp_message(stdin, &req).await.is_err() {
        return;
    }
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, read_lsp_message(reader)).await {
            Ok(Ok(Some(msg))) => {
                if msg.get("id").and_then(Value::as_u64) == Some(shutdown_id) {
                    break;
                }
            }
            _ => break,
        }
    }
    let _ = write_lsp_message(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    )
    .await;
}

#[derive(Debug, Clone, Copy)]
enum PendingLspReq {
    Definition,
    Hover,
    Completion,
    Rename,
}

enum LspLoopExit {
    CleanShutdown,
    ErrorAlreadyReported,
    Disconnected(String),
}

async fn run_lsp_loop<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    kind: LspKind,
    root: PathBuf,
    stdin: &mut W,
    reader: &mut R,
    cmd_rx: &mut mpsc::UnboundedReceiver<LspCommand>,
    out: &mpsc::UnboundedSender<LspEvent>,
) -> LspLoopExit {
    let mut initialized = false;
    let mut pre_init: VecDeque<LspCommand> = VecDeque::new();
    let mut next_id: u64 = 2;
    let mut pending: HashMap<u64, PendingLspReq> = HashMap::new();

    loop {
        tokio::select! {
            cmd_opt = cmd_rx.recv() => {
                let Some(c) = cmd_opt else {
                    if initialized {
                        graceful_lsp_shutdown(stdin, reader, next_id).await;
                    }
                    return LspLoopExit::CleanShutdown;
                };
                if matches!(c, LspCommand::ShutdownAll) {
                    if initialized {
                        graceful_lsp_shutdown(stdin, reader, next_id).await;
                    }
                    return LspLoopExit::CleanShutdown;
                }
                if !initialized {
                    pre_init.push_back(c);
                    continue;
                }
                if let Err(e) = send_lsp_command(stdin, c, &mut next_id, &mut pending).await {
                    return LspLoopExit::Disconnected(e);
                }
            }
            msg_res = read_lsp_message(reader) => {
                match msg_res {
                    Ok(Some(msg)) => {
                        if let Some(id) = msg.get("id").cloned() {
                            if msg.get("method").is_some() {
                                // Server -> client request: reply gracefully with null so server never blocks.
                                let resp = json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null });
                                if let Err(e) = write_lsp_message(stdin, &resp).await {
                                    return LspLoopExit::Disconnected(e);
                                }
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
                                    return LspLoopExit::ErrorAlreadyReported;
                                }
                                initialized = true;
                                if let Err(e) = write_lsp_message(stdin, &json!({
                                    "jsonrpc": "2.0",
                                    "method": "initialized",
                                    "params": {}
                                })).await {
                                    return LspLoopExit::Disconnected(e);
                                }
                                let _ = out.send(LspEvent::ServerStatus {
                                    kind,
                                    root: root.clone(),
                                    status: LspStatus::Ready,
                                });
                                while let Some(queued) = pre_init.pop_front() {
                                    if let Err(e) = send_lsp_command(stdin, queued, &mut next_id, &mut pending).await {
                                        return LspLoopExit::Disconnected(format!(
                                            "Falha ao drenar comandos iniciais do LSP: {}",
                                            e
                                        ));
                                    }
                                }
                            } else if let Some(req_id) = id.as_u64() {
                                if let Some(req_kind) = pending.remove(&req_id) {
                                    if let Some(err) = msg.get("error") {
                                        let err_msg = err
                                            .get("message")
                                            .and_then(Value::as_str)
                                            .unwrap_or("Erro na requisição LSP")
                                            .to_string();
                                        let _ = out.send(LspEvent::RequestError(err_msg));
                                    } else {
                                        let res = msg.get("result").unwrap_or(&Value::Null);
                                        match req_kind {
                                            PendingLspReq::Definition => {
                                                let locations = parse_definition_locations(res);
                                                let _ = out.send(LspEvent::DefinitionResult { locations });
                                            }
                                            PendingLspReq::Hover => {
                                                let markdown = parse_hover_text(res).unwrap_or_default();
                                                let _ = out.send(LspEvent::HoverResult { markdown });
                                            }
                                            PendingLspReq::Completion => {
                                                let items = parse_completion_items(res);
                                                let _ = out.send(LspEvent::CompletionResult { items });
                                            }
                                            PendingLspReq::Rename => {
                                                let edits = parse_workspace_edit(res);
                                                let _ = out.send(LspEvent::RenameResult { edits });
                                            }
                                        }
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
                    Ok(None) => {
                        return LspLoopExit::Disconnected(
                            "Processo LSP encerrou stdout inesperadamente.".into(),
                        );
                    }
                    Err(e) => {
                        return LspLoopExit::Disconnected(e);
                    }
                }
            }
        }
    }
}

async fn send_lsp_command<W: AsyncWrite + Unpin>(
    stdin: &mut W,
    cmd: LspCommand,
    next_id: &mut u64,
    pending: &mut HashMap<u64, PendingLspReq>,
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
        LspCommand::Definition {
            path,
            line,
            character,
            ..
        } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingLspReq::Definition);
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "textDocument/definition",
                    "params": {
                        "textDocument": { "uri": path_to_file_uri(&path) },
                        "position": { "line": line, "character": character }
                    }
                }),
            )
            .await
        }
        LspCommand::Hover {
            path,
            line,
            character,
            ..
        } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingLspReq::Hover);
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "textDocument/hover",
                    "params": {
                        "textDocument": { "uri": path_to_file_uri(&path) },
                        "position": { "line": line, "character": character }
                    }
                }),
            )
            .await
        }
        LspCommand::Completion {
            path,
            line,
            character,
            ..
        } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingLspReq::Completion);
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "textDocument/completion",
                    "params": {
                        "textDocument": { "uri": path_to_file_uri(&path) },
                        "position": { "line": line, "character": character }
                    }
                }),
            )
            .await
        }
        LspCommand::Rename {
            path,
            line,
            character,
            new_name,
            ..
        } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingLspReq::Rename);
            write_lsp_message(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "textDocument/rename",
                    "params": {
                        "textDocument": { "uri": path_to_file_uri(&path) },
                        "position": { "line": line, "character": character },
                        "newName": new_name
                    }
                }),
            )
            .await
        }
        LspCommand::ShutdownAll => Ok(()),
    }
}

pub fn parse_definition_locations(result: &Value) -> Vec<LspLocation> {
    fn one(val: &Value) -> Option<LspLocation> {
        let (uri, range) = if let Some(u) = val.get("targetUri").and_then(Value::as_str) {
            (u, val.get("targetSelectionRange").or_else(|| val.get("targetRange"))?)
        } else {
            (val.get("uri").and_then(Value::as_str)?, val.get("range")?)
        };
        let path = file_uri_to_path(uri)?;
        let start = range.get("start")?;
        let line = start
            .get("line")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        let character = start
            .get("character")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        Some(LspLocation { path, line, character })
    }
    if let Some(arr) = result.as_array() {
        arr.iter().filter_map(one).collect()
    } else if result.is_object() {
        one(result).into_iter().collect()
    } else {
        Vec::new()
    }
}

pub fn parse_hover_text(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    if let Some(s) = contents.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    if let Some(val) = contents.get("value").and_then(Value::as_str) {
        let t = val.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    if let Some(arr) = contents.as_array() {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .or_else(|| item.get("value").and_then(Value::as_str).map(str::to_string))
            })
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(parts.join("\n\n"));
        }
    }
    None
}

pub fn parse_completion_items(result: &Value) -> Vec<LspCompletionItem> {
    let arr = result
        .as_array()
        .or_else(|| result.get("items").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .take(30)
        .filter_map(|item| {
            let label = item.get("label").and_then(Value::as_str)?.trim().to_string();
            if label.is_empty() {
                return None;
            }
            let raw_insert = item
                .get("insertText")
                .and_then(Value::as_str)
                .or_else(|| {
                    item.get("textEdit")
                        .and_then(|te| te.get("newText"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(&label);
            // Strip simple LSP snippet placeholders like `$0` / `${1:name}`
            let insert_text = strip_snippet_placeholders(raw_insert);
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(LspCompletionItem {
                label,
                insert_text,
                detail,
            })
        })
        .collect()
}

fn strip_snippet_placeholders(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(close_rel) = s[i + 2..].find('}') {
                    let inner = &s[i + 2..i + 2 + close_rel];
                    if let Some(colon) = inner.find(':') {
                        out.push_str(&inner[colon + 1..]);
                    }
                    i += 2 + close_rel + 1;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn parse_workspace_edit(result: &Value) -> Vec<LspFileTextEdit> {
    fn parse_edit(val: &Value) -> Option<LspTextEdit> {
        let range = val.get("range")?;
        let start = range.get("start")?;
        let end = range.get("end")?;
        Some(LspTextEdit {
            start_line: start.get("line").and_then(Value::as_u64)?.min(u32::MAX as u64) as u32,
            start_char: start
                .get("character")
                .and_then(Value::as_u64)?
                .min(u32::MAX as u64) as u32,
            end_line: end.get("line").and_then(Value::as_u64)?.min(u32::MAX as u64) as u32,
            end_char: end
                .get("character")
                .and_then(Value::as_u64)?
                .min(u32::MAX as u64) as u32,
            new_text: val.get("newText").and_then(Value::as_str)?.to_string(),
        })
    }

    let mut by_path: HashMap<PathBuf, Vec<LspTextEdit>> = HashMap::new();
    if let Some(changes) = result.get("changes").and_then(Value::as_object) {
        for (uri, arr) in changes {
            let Some(path) = file_uri_to_path(uri) else {
                continue;
            };
            if let Some(edits_arr) = arr.as_array() {
                let entry = by_path.entry(path).or_default();
                for e in edits_arr.iter().filter_map(parse_edit) {
                    entry.push(e);
                }
            }
        }
    }
    if let Some(doc_changes) = result.get("documentChanges").and_then(Value::as_array) {
        for dc in doc_changes {
            let Some(uri) = dc
                .get("textDocument")
                .and_then(|td| td.get("uri"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(path) = file_uri_to_path(uri) else {
                continue;
            };
            if let Some(edits_arr) = dc.get("edits").and_then(Value::as_array) {
                let entry = by_path.entry(path).or_default();
                for e in edits_arr.iter().filter_map(parse_edit) {
                    entry.push(e);
                }
            }
        }
    }
    let mut out: Vec<LspFileTextEdit> = by_path
        .into_iter()
        .filter(|(_, edits)| !edits.is_empty())
        .map(|(path, edits)| LspFileTextEdit { path, edits })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub fn apply_lsp_text_edits(content: &str, edits: &[LspTextEdit]) -> String {
    if edits.is_empty() {
        return content.to_string();
    }
    let mut line_starts: Vec<usize> = vec![0];
    for (idx, b) in content.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }

    let pos_to_byte = |line: u32, col: u32| -> usize {
        let l = (line as usize).min(line_starts.len().saturating_sub(1));
        let start = line_starts[l];
        let end = line_starts.get(l + 1).copied().unwrap_or(content.len());
        let slice = &content[start..end];
        let target_utf16 = col as usize;
        let mut utf16_off = 0usize;
        let mut byte_off = 0usize;
        for ch in slice.chars() {
            if utf16_off >= target_utf16 {
                return start + byte_off;
            }
            utf16_off += ch.len_utf16();
            byte_off += ch.len_utf8();
        }
        start + byte_off
    };

    let mut ranges: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| {
            let s = pos_to_byte(e.start_line, e.start_char);
            let en = pos_to_byte(e.end_line, e.end_char);
            (s.min(en), s.max(en), e.new_text.as_str())
        })
        .collect();
    ranges.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut non_overlapping: Vec<(usize, usize, &str)> = Vec::with_capacity(ranges.len());
    let mut last_end = 0usize;
    for (s, e, replacement) in ranges {
        if !non_overlapping.is_empty() && s < last_end {
            continue;
        }
        last_end = e;
        non_overlapping.push((s, e, replacement));
    }

    let mut out = content.to_string();
    for (s, e, replacement) in non_overlapping.into_iter().rev() {
        if s <= e && e <= out.len() {
            out.replace_range(s..e, replacement);
        }
    }
    out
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

    #[tokio::test]
    async fn lsp_pre_init_drain_failure_exits_loop_immediately() {
        struct FailAfterFirstFlush {
            flushes: usize,
        }

        impl AsyncWrite for FailAfterFirstFlush {
            fn poll_write(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
                buf: &[u8],
            ) -> std::task::Poll<std::io::Result<usize>> {
                if self.flushes >= 1 {
                    return std::task::Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "pipe fechado",
                    )));
                }
                std::task::Poll::Ready(Ok(buf.len()))
            }

            fn poll_flush(
                mut self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                self.flushes += 1;
                std::task::Poll::Ready(Ok(()))
            }

            fn poll_shutdown(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Ok(()))
            }
        }

        struct DelayedReader {
            inner: std::io::Cursor<Vec<u8>>,
            yielded_once: bool,
        }

        impl tokio::io::AsyncRead for DelayedReader {
            fn poll_read(
                mut self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
                buf: &mut tokio::io::ReadBuf<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                if !self.yielded_once {
                    self.yielded_once = true;
                    cx.waker().wake_by_ref();
                    return std::task::Poll::Pending;
                }
                std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
            }
        }

        let mut wire = Vec::new();
        let init_ok = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "capabilities": {} }
        });
        write_lsp_message(&mut wire, &init_ok).await.unwrap();
        // Force the first select! poll to drain pre-queued DidOpen into `pre_init`
        // before the `initialize` response becomes readable (eliminates select! race).
        let mut reader = BufReader::new(DelayedReader {
            inner: std::io::Cursor::new(wire),
            yielded_once: false,
        });
        let mut sink = FailAfterFirstFlush { flushes: 0 };
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

        // Queue a DidOpen BEFORE initialize response is read, then verify broken pipe exits immediately.
        cmd_tx
            .send(LspCommand::DidOpen {
                root: PathBuf::from(r"C:\repo"),
                kind: LspKind::RustAnalyzer,
                path: PathBuf::from(r"C:\repo\src\main.rs"),
                language_id: "rust".into(),
                version: 1,
                text: "fn main() {}".into(),
            })
            .unwrap();

        let exit = run_lsp_loop(
            LspKind::RustAnalyzer,
            PathBuf::from(r"C:\repo"),
            &mut sink,
            &mut reader,
            &mut cmd_rx,
            &ev_tx,
        )
        .await;

        assert!(matches!(exit, LspLoopExit::Disconnected(msg) if msg.contains("drenar")));
        assert!(matches!(
            ev_rx.try_recv().unwrap(),
            LspEvent::ServerStatus { status: LspStatus::Ready, .. }
        ));
    }

    #[test]
    fn parses_definition_hover_completion_and_applies_rename_edits() {
        let locs = parse_definition_locations(&json!([{
            "targetUri": "file:///C:/repo/src/lib.rs",
            "targetSelectionRange": { "start": { "line": 12, "character": 4 }, "end": { "line": 12, "character": 10 } }
        }]));
        assert_eq!(locs.len(), 1);
        assert_eq!(locs[0].line, 12);

        let hover = parse_hover_text(&json!({
            "contents": { "kind": "markdown", "value": "```rust\nfn foo() -> i32\n```" }
        }))
        .unwrap();
        assert!(hover.contains("fn foo()"));

        let items = parse_completion_items(&json!({
            "items": [{ "label": "println!", "insertText": "println!(\"${1:msg}\")$0", "detail": "macro" }]
        }));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].insert_text, "println!(\"msg\")");

        let ws_edits = parse_workspace_edit(&json!({
            "changes": {
                "file:///C:/repo/src/lib.rs": [
                    { "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 6 } }, "newText": "bar" },
                    { "range": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 7 } }, "newText": "bar" }
                ]
            }
        }));
        assert_eq!(ws_edits.len(), 1);
        let updated = apply_lsp_text_edits("fn foo() {}\nlet foo = 1;\n", &ws_edits[0].edits);
        assert_eq!(updated, "fn bar() {}\nlet bar = 1;\n");
    }

    #[tokio::test]
    async fn rejects_oversized_content_length_and_headers() {
        let huge = format!("Content-Length: {}\r\n\r\n", MAX_LSP_CONTENT_LENGTH as u64 + 1);
        let mut reader = BufReader::new(std::io::Cursor::new(huge.into_bytes()));
        assert!(read_lsp_message(&mut reader).await.is_err());

        let absurd = b"Content-Length: 999999999999\r\n\r\n";
        let mut reader2 = BufReader::new(std::io::Cursor::new(absurd.as_slice()));
        assert!(read_lsp_message(&mut reader2).await.is_err());

        let mut many_headers = String::new();
        for i in 0..=MAX_LSP_HEADER_LINES {
            many_headers.push_str(&format!("X-H-{}: v\r\n", i));
        }
        many_headers.push_str("\r\n");
        let mut reader3 = BufReader::new(std::io::Cursor::new(many_headers.into_bytes()));
        assert!(read_lsp_message(&mut reader3).await.is_err());

        let long_line = format!("X-Big: {}\r\n\r\n", "a".repeat(MAX_LSP_HEADER_LINE_BYTES + 1));
        let mut reader4 = BufReader::new(std::io::Cursor::new(long_line.into_bytes()));
        assert!(read_lsp_message(&mut reader4).await.is_err());
    }

    #[test]
    fn apply_lsp_text_edits_uses_utf16_offsets_and_skips_overlaps() {
        // "let s = \"🦀\"; let foo = 1;"
        // '🦀' occupies 2 UTF-16 code units (4 UTF-8 bytes), so "foo" starts at UTF-16 col 18.
        let line = "let s = \"🦀\"; let foo = 1;";
        let updated = apply_lsp_text_edits(
            line,
            &[LspTextEdit {
                start_line: 0,
                start_char: 18,
                end_line: 0,
                end_char: 21,
                new_text: "bar".into(),
            }],
        );
        assert_eq!(updated, "let s = \"🦀\"; let bar = 1;");

        // Overlapping edits: second edit starts before the first ends and must be skipped safely.
        let overlap = apply_lsp_text_edits(
            "abcdef",
            &[
                LspTextEdit {
                    start_line: 0,
                    start_char: 1,
                    end_line: 0,
                    end_char: 4,
                    new_text: "X".into(),
                },
                LspTextEdit {
                    start_line: 0,
                    start_char: 2,
                    end_line: 0,
                    end_char: 5,
                    new_text: "Y".into(),
                },
            ],
        );
        assert_eq!(overlap, "aXef");
    }
}
