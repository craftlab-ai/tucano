//! Persistent streaming Agent Client Protocol (ACP) client over `agy acp --stdio`.
//!
//! Mirrors Orca's official Antigravity integration:
//! - JSON-RPC 2.0 over stdin/stdout with concurrent read/write loop
//! - Live streaming of `agent_message_chunk`, `agent_thought_chunk`, `tool_call*`, `usage_update`
//! - Interactive `session/request_permission` handling (questions `interaction_*`, security warnings)
//! - Immediate `session/cancel` and `session/set_config_option` support

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use iced::futures::SinkExt;
use iced::Subscription;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::mpsc;

use crate::agy::{find_agy_binary, AgyModel, AgyModelFamily};
use crate::mcp::{build_acp_mcp_servers, McpCapabilities, McpServerConfig};
use crate::model::{badge_for, Mode, WorkStep};
use crate::process_host;

const RECONNECT_BACKOFF_SECS: [u64; 5] = [1, 2, 5, 5, 5];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPermission {
    pub rpc_id: u64,
    pub session_id: String,
    pub title: String,
    pub is_question: bool,
    pub warning: Option<String>,
    pub options: Vec<PermissionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentQuestion {
    pub question: String,
    pub options: Vec<String>,
    pub is_multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingQuestions {
    pub tool_call_id: String,
    pub session_id: String,
    pub source_msg_id: Option<usize>,
    pub questions: Vec<AgentQuestion>,
    pub active_index: usize,
    pub selected: Vec<Vec<usize>>,
    pub other_selected: Vec<bool>,
    pub other_texts: Vec<String>,
    pub collapsed: bool,
}

pub fn split_recommended_prefix(opt: &str) -> (&str, bool) {
    let trimmed = opt.trim();
    for prefix in ["(recommended)", "(recomendado)"] {
        if trimmed.len() >= prefix.len()
            && trimmed
                .get(..prefix.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            return (trimmed[prefix.len()..].trim_start(), true);
        }
    }
    (trimmed, false)
}

impl PendingQuestions {
    pub fn new(
        tool_call_id: String,
        session_id: String,
        source_msg_id: Option<usize>,
        questions: Vec<AgentQuestion>,
    ) -> Self {
        let len = questions.len();
        Self {
            tool_call_id,
            session_id,
            source_msg_id,
            questions,
            active_index: 0,
            selected: vec![Vec::new(); len],
            other_selected: vec![false; len],
            other_texts: vec![String::new(); len],
            collapsed: false,
        }
    }

    pub fn toggle_option(&mut self, q_idx: usize, opt_idx: usize) {
        let Some(q) = self.questions.get(q_idx) else {
            return;
        };
        if opt_idx >= q.options.len() {
            return;
        }
        if !q.is_multi_select {
            self.selected[q_idx] = vec![opt_idx];
            self.other_selected[q_idx] = false;
        } else if let Some(pos) = self.selected[q_idx].iter().position(|&i| i == opt_idx) {
            self.selected[q_idx].remove(pos);
        } else {
            self.selected[q_idx].push(opt_idx);
            self.selected[q_idx].sort_unstable();
        }
    }

    pub fn toggle_other(&mut self, q_idx: usize) {
        let Some(q) = self.questions.get(q_idx) else {
            return;
        };
        let next = !self.other_selected[q_idx];
        self.other_selected[q_idx] = next;
        if !q.is_multi_select && next {
            self.selected[q_idx].clear();
        }
    }

    pub fn set_other_text(&mut self, q_idx: usize, value: String) {
        let Some(q) = self.questions.get(q_idx) else {
            return;
        };
        let has_text = !value.trim().is_empty();
        self.other_texts[q_idx] = value;
        if has_text {
            self.other_selected[q_idx] = true;
            if !q.is_multi_select {
                self.selected[q_idx].clear();
            }
        }
    }

    pub fn is_question_answered(&self, q_idx: usize) -> bool {
        let has_preset = self.selected.get(q_idx).is_some_and(|s| !s.is_empty());
        let has_other = self.other_selected.get(q_idx).copied().unwrap_or(false)
            && !self
                .other_texts
                .get(q_idx)
                .map(|s| s.trim().is_empty())
                .unwrap_or(true);
        has_preset || has_other
    }

    pub fn answered_count(&self) -> usize {
        (0..self.questions.len())
            .filter(|&i| self.is_question_answered(i))
            .count()
    }

    pub fn can_submit(&self) -> bool {
        self.answered_count() > 0
    }

    pub fn next_unanswered_after(&self, q_idx: usize) -> Option<usize> {
        let len = self.questions.len();
        if len == 0 {
            return None;
        }
        ((q_idx + 1)..len)
            .chain(0..q_idx.min(len))
            .find(|&i| !self.is_question_answered(i))
    }

    pub fn format_answers_prompt(&self) -> String {
        let multi = self.questions.len() > 1;
        let mut blocks = Vec::new();
        for (i, q) in self.questions.iter().enumerate() {
            let mut parts = Vec::new();
            if let Some(sel) = self.selected.get(i) {
                for &opt_idx in sel {
                    if let Some(opt) = q.options.get(opt_idx) {
                        let (clean, _) = split_recommended_prefix(opt);
                        if !clean.is_empty() {
                            parts.push(clean.to_string());
                        }
                    }
                }
            }
            if self.other_selected.get(i).copied().unwrap_or(false) {
                if let Some(txt) = self.other_texts.get(i) {
                    let trimmed = txt.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
            if parts.is_empty() {
                continue;
            }
            let ans = parts.join(", ");
            if multi {
                blocks.push(format!("{}. {}\nResposta: {}", i + 1, q.question, ans));
            } else {
                blocks.push(format!("{}\nResposta: {}", q.question, ans));
            }
        }
        blocks.join("\n\n")
    }
}

#[derive(Debug, Clone)]
pub struct SessionBootstrap {
    pub conv_id: usize,
    pub session_id: String,
    pub models: Vec<AgyModelFamily>,
    pub tier_name: Option<String>,
}

pub const MAIN_WORKER: &str = "main";

pub fn worktree_worker_key(conv_id: usize) -> String {
    format!("wt-{}", conv_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptImage {
    pub name: String,
    pub mime_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptResource {
    pub uri: String,
    pub rel_path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptPayload {
    pub text: String,
    pub images: Vec<PromptImage>,
    pub resources: Vec<PromptResource>,
}

pub fn parse_prompt_capabilities(init_result: &Value) -> (bool, bool) {
    let caps = init_result
        .get("agentCapabilities")
        .and_then(|c| c.get("promptCapabilities"));
    let Some(caps) = caps else {
        return (false, false);
    };
    let image = caps.get("image").and_then(Value::as_bool).unwrap_or(false);
    let embedded = caps
        .get("embeddedContext")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    (image, embedded)
}

pub fn parse_mcp_capabilities(init_result: &Value) -> McpCapabilities {
    let agent_caps = init_result
        .get("agentCapabilities")
        .or_else(|| init_result.get("agent_capabilities"));
    let Some(caps) = agent_caps.and_then(|c| {
        c.get("mcpCapabilities")
            .or_else(|| c.get("mcp_capabilities"))
    }) else {
        return McpCapabilities::default();
    };
    McpCapabilities {
        http: caps.get("http").and_then(Value::as_bool).unwrap_or(false),
        sse: caps.get("sse").and_then(Value::as_bool).unwrap_or(false),
    }
}

pub fn build_prompt_blocks(
    payload: &PromptPayload,
    supports_image: bool,
    supports_embedded_context: bool,
) -> Vec<Value> {
    let mut blocks = Vec::new();
    for img in &payload.images {
        if supports_image {
            blocks.push(json!({
                "type": "image",
                "mimeType": img.mime_type,
                "data": img.data_base64
            }));
        } else {
            blocks.push(json!({
                "type": "text",
                "text": format!("[Imagem anexada '{}' omitida: servidor ACP não anunciou suporte a imagens]", img.name)
            }));
        }
    }

    for res in &payload.resources {
        if supports_embedded_context {
            blocks.push(json!({
                "type": "resource",
                "resource": {
                    "uri": res.uri,
                    "mimeType": "text/plain",
                    "text": res.text
                }
            }));
        } else {
            blocks.push(json!({
                "type": "text",
                "text": format!("--- Contexto: {} ---\n{}\n--- Fim de {} ---", res.rel_path, res.text, res.rel_path)
            }));
        }
    }

    let text = payload.text.trim();
    if !text.is_empty() {
        blocks.push(json!({ "type": "text", "text": payload.text }));
    } else if !blocks.is_empty() {
        blocks.push(json!({ "type": "text", "text": "Analise os anexos enviados." }));
    }
    blocks
}

#[derive(Debug, Clone)]
pub enum AcpCommand {
    EnsureSession {
        worker_key: String,
        conv_id: usize,
        cwd: PathBuf,
        model_value: Option<String>,
        effort: Option<String>,
        mode: Mode,
        mcp_servers: Vec<McpServerConfig>,
    },
    LoadSession {
        worker_key: String,
        conv_id: usize,
        session_id: String,
        cwd: PathBuf,
        model_value: Option<String>,
        effort: Option<String>,
        mode: Mode,
        mcp_servers: Vec<McpServerConfig>,
    },
    ForkSession {
        worker_key: String,
        new_conv_id: usize,
        source_session_id: String,
        cwd: PathBuf,
        mode: Mode,
        mcp_servers: Vec<McpServerConfig>,
    },
    SetConfig {
        worker_key: String,
        session_id: String,
        config_id: String,
        value: String,
    },
    SendPrompt {
        worker_key: String,
        session_id: String,
        payload: PromptPayload,
    },
    ReplyPermission {
        worker_key: String,
        rpc_id: u64,
        option_id: Option<String>,
    },
    Cancel {
        worker_key: String,
        session_id: String,
    },
    CloseWorker {
        worker_key: String,
    },
}

impl AcpCommand {
    pub fn target_worker(&self) -> &str {
        match self {
            Self::EnsureSession { worker_key, .. }
            | Self::LoadSession { worker_key, .. }
            | Self::ForkSession { worker_key, .. }
            | Self::SetConfig { worker_key, .. }
            | Self::SendPrompt { worker_key, .. }
            | Self::ReplyPermission { worker_key, .. }
            | Self::Cancel { worker_key, .. }
            | Self::CloseWorker { worker_key } => worker_key.as_str(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum AcpEvent {
    Ready(mpsc::UnboundedSender<AcpCommand>),
    Connected {
        worker_key: String,
        supports_image: bool,
        supports_embedded_context: bool,
        mcp_capabilities: McpCapabilities,
    },
    Reconnecting {
        worker_key: String,
        attempt: u32,
    },
    SessionReady(SessionBootstrap),
    SessionForked {
        new_conv_id: usize,
        session_id: String,
    },
    TextDelta {
        session_id: String,
        text: String,
    },
    ThoughtDelta {
        session_id: String,
        text: String,
    },
    ToolUpdate {
        session_id: String,
        tool_call_id: String,
        step: WorkStep,
        done: bool,
    },
    UsageUpdate {
        session_id: String,
        used: u64,
        size: u64,
        turn_tokens: Option<u64>,
    },
    PermissionRequest {
        worker_key: String,
        request: PendingPermission,
    },
    AskQuestions {
        session_id: String,
        tool_call_id: String,
        questions: Vec<AgentQuestion>,
    },
    TurnFinished {
        session_id: String,
        stop_reason: String,
        total_tokens: Option<u64>,
        error: Option<String>,
    },
    Error {
        worker_key: String,
        message: String,
    },
}

enum PendingRpc {
    Init,
    NewSession {
        conv_id: usize,
        model_value: Option<String>,
        effort: Option<String>,
        mode: Mode,
    },
    LoadSession {
        conv_id: usize,
        session_id: String,
        cwd: PathBuf,
        model_value: Option<String>,
        effort: Option<String>,
        mode: Mode,
        mcp_servers: Vec<McpServerConfig>,
    },
    ForkSession {
        new_conv_id: usize,
        mode: Mode,
    },
    Prompt {
        session_id: String,
    },
    SetConfig,
}

pub fn subscription() -> Subscription<AcpEvent> {
    Subscription::run(acp_stream)
}

fn acp_stream() -> impl iced::futures::Stream<Item = AcpEvent> {
    iced::stream::channel(256, |mut out| async move {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<AcpCommand>();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AcpEvent>();
        let _ = out.send(AcpEvent::Ready(cmd_tx)).await;

        let mut bin_opt = find_agy_binary();
        let mut workers: HashMap<String, mpsc::UnboundedSender<AcpCommand>> = HashMap::new();

        if let Some(ref bin) = bin_opt {
            let (main_tx, main_rx) = mpsc::unbounded_channel();
            workers.insert(MAIN_WORKER.into(), main_tx);
            tokio::spawn(run_acp_worker(
                MAIN_WORKER.into(),
                bin.clone(),
                main_rx,
                ev_tx.clone(),
            ));
        } else {
            let _ = out
                .send(AcpEvent::Error {
                    worker_key: MAIN_WORKER.into(),
                    message: "CLI oficial `agy` não encontrada. Instale o Antigravity CLI para usar ACP."
                        .into(),
                })
                .await;
        }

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
                    handle_acp_router_command(
                        cmd,
                        &mut bin_opt,
                        &mut workers,
                        &ev_tx,
                        find_agy_binary,
                        |key, bin, wrx, tx| {
                            tokio::spawn(run_acp_worker(key, bin, wrx, tx));
                        },
                    );
                }
            }
        }
    })
}

fn handle_acp_router_command<F, S>(
    cmd: AcpCommand,
    bin_opt: &mut Option<PathBuf>,
    workers: &mut HashMap<String, mpsc::UnboundedSender<AcpCommand>>,
    ev_tx: &mpsc::UnboundedSender<AcpEvent>,
    mut find_bin: F,
    mut spawn_worker: S,
) where
    F: FnMut() -> Option<PathBuf>,
    S: FnMut(String, PathBuf, mpsc::UnboundedReceiver<AcpCommand>, mpsc::UnboundedSender<AcpEvent>),
{
    if let AcpCommand::CloseWorker { worker_key } = cmd {
        if let Some(wtx) = workers.remove(&worker_key) {
            let _ = wtx.send(AcpCommand::CloseWorker { worker_key });
        }
        return;
    }
    if bin_opt.is_none() {
        *bin_opt = find_bin();
    }
    let Some(bin) = bin_opt.as_ref() else {
        let key = cmd.target_worker().to_string();
        let _ = ev_tx.send(AcpEvent::Error {
            worker_key: key,
            message: "CLI oficial `agy` não encontrada. Instale o Antigravity CLI para usar ACP."
                .into(),
        });
        if let AcpCommand::SendPrompt { session_id, .. } = cmd {
            let _ = ev_tx.send(AcpEvent::TurnFinished {
                session_id,
                stop_reason: "error".into(),
                total_tokens: None,
                error: Some("CLI oficial `agy` não encontrada.".into()),
            });
        }
        return;
    };

    route_worker_command(workers, cmd, |key| {
        let (wtx, wrx) = mpsc::unbounded_channel();
        spawn_worker(key.to_string(), bin.clone(), wrx, ev_tx.clone());
        wtx
    });
}

fn route_worker_command<F>(
    workers: &mut HashMap<String, mpsc::UnboundedSender<AcpCommand>>,
    cmd: AcpCommand,
    mut spawn_worker: F,
) where
    F: FnMut(&str) -> mpsc::UnboundedSender<AcpCommand>,
{
    let key = cmd.target_worker().to_string();
    if let Some(wtx) = workers.get(&key) {
        match wtx.send(cmd) {
            Ok(()) => return,
            Err(mpsc::error::SendError(unsent)) => {
                workers.remove(&key);
                let new_tx = spawn_worker(&key);
                let _ = new_tx.send(unsent);
                workers.insert(key, new_tx);
                return;
            }
        }
    }
    let new_tx = spawn_worker(&key);
    let _ = new_tx.send(cmd);
    workers.insert(key, new_tx);
}

async fn run_acp_worker(
    worker_key: String,
    bin: PathBuf,
    mut cmd_rx: mpsc::UnboundedReceiver<AcpCommand>,
    out: mpsc::UnboundedSender<AcpEvent>,
) {
    let mut reconnect_attempts: usize = 0;
    let mut pre_init_queue: VecDeque<AcpCommand> = VecDeque::new();
    let mut active_generation: u64 = 0;

    'reconnect: loop {
        active_generation = active_generation.wrapping_add(1);
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["acp", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        process_host::apply_no_window(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                prune_stale_pre_init_commands(&mut pre_init_queue, &out);
                if reconnect_attempts >= RECONNECT_BACKOFF_SECS.len() {
                    let _ = out.send(AcpEvent::Error {
                        worker_key: worker_key.clone(),
                        message: format!(
                            "Falha ao reconectar ao `agy acp --stdio` após {} tentativas: {}",
                            RECONNECT_BACKOFF_SECS.len(),
                            e
                        ),
                    });
                    return;
                }
                let delay = RECONNECT_BACKOFF_SECS[reconnect_attempts];
                reconnect_attempts += 1;
                let _ = out.send(AcpEvent::Reconnecting {
                    worker_key: worker_key.clone(),
                    attempt: reconnect_attempts as u32,
                });
                if sleep_or_closed(&mut cmd_rx, &mut pre_init_queue, delay).await {
                    prune_stale_pre_init_commands(&mut pre_init_queue, &out);
                    break 'reconnect;
                }
                continue 'reconnect;
            }
        };

        let job = child.id().and_then(process_host::attach_child_pid);
        let stderr_ring = child.stderr.take().map(process_host::spawn_stderr_reader);

        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill().await;
            tokio::task::yield_now().await;
            drop(job);
            let _ = out.send(AcpEvent::Error {
                worker_key: worker_key.clone(),
                message: append_stderr_tail(
                    "Falha ao capturar stdin/stdout do servidor ACP.".into(),
                    stderr_ring.as_ref(),
                ),
            });
            return;
        };

        let mut lines = BufReader::new(stdout).lines();
        let mut next_id: u64 = 1;
        let mut pending: HashMap<u64, PendingRpc> = HashMap::new();
        let mut pending_rpc_generations: HashMap<String, u64> = HashMap::new();
        let mut initialized = false;
        let mut supports_image = false;
        let mut supports_embedded_context = false;
        let mut mcp_capabilities = McpCapabilities::default();

        let init_id = next_id;
        next_id += 1;
        pending.insert(init_id, PendingRpc::Init);
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "tucano", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        if let Err(e) = write_json(&mut stdin, &init_req).await {
            let _ = child.kill().await;
            tokio::task::yield_now().await;
            drop(job);
            prune_stale_pre_init_commands(&mut pre_init_queue, &out);
            if reconnect_attempts >= RECONNECT_BACKOFF_SECS.len() {
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.clone(),
                    message: append_stderr_tail(
                        format!(
                            "Falha no initialize ACP após {} tentativas: {}",
                            RECONNECT_BACKOFF_SECS.len(),
                            e
                        ),
                        stderr_ring.as_ref(),
                    ),
                });
                return;
            }
            let delay = RECONNECT_BACKOFF_SECS[reconnect_attempts];
            reconnect_attempts += 1;
            let _ = out.send(AcpEvent::Reconnecting {
                worker_key: worker_key.clone(),
                attempt: reconnect_attempts as u32,
            });
            if sleep_or_closed(&mut cmd_rx, &mut pre_init_queue, delay).await {
                prune_stale_pre_init_commands(&mut pre_init_queue, &out);
                break 'reconnect;
            }
            continue 'reconnect;
        }

        let mut unexpected_exit = false;
        let mut cmd_closed = false;

        loop {
            tokio::select! {
                cmd_opt = cmd_rx.recv() => {
                    let Some(c) = cmd_opt else {
                        cmd_closed = true;
                        break;
                    };
                    if matches!(c, AcpCommand::CloseWorker { .. }) {
                        cmd_closed = true;
                        break;
                    }
                    if !initialized {
                        pre_init_queue.push_back(c);
                        continue;
                    }
                    if dispatch_acp_command(
                        &worker_key,
                        c,
                        &mut stdin,
                        &mut next_id,
                        &mut pending,
                        &mut pending_rpc_generations,
                        active_generation,
                        &out,
                        supports_image,
                        supports_embedded_context,
                        mcp_capabilities,
                    ).await {
                        unexpected_exit = true;
                        break;
                    }
                }
                line_res = lines.next_line() => {
                    let Ok(Some(line)) = line_res else {
                        unexpected_exit = true;
                        break;
                    };
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };

                    if let Some(method) = msg.get("method").and_then(Value::as_str) {
                        if method == "session/update" {
                            if let Some(ev) = parse_session_update(&msg) {
                                let _ = out.send(ev);
                            }
                            if let Some(q_ev) = parse_ask_questions_from_update(&msg) {
                                let _ = out.send(q_ev);
                            }
                        } else if method == "session/request_permission" {
                            if let Some(req) = parse_permission_request(&msg) {
                                pending_rpc_generations
                                    .insert(req.rpc_id.to_string(), active_generation);
                                let _ = out.send(AcpEvent::PermissionRequest {
                                    worker_key: worker_key.clone(),
                                    request: req,
                                });
                            }
                        }
                        continue;
                    }

                    let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                        continue;
                    };
                    let Some(kind) = pending.remove(&id) else {
                        continue;
                    };

                    if let Some(err) = msg.get("error") {
                        let err_msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Erro RPC desconhecido")
                            .to_string();
                        match kind {
                            PendingRpc::LoadSession { conv_id, cwd, model_value, effort, mode, mcp_servers, .. }
                                if should_fallback_load_to_new(err) =>
                            {
                                if let Err(e) = send_session_new(
                                    &mut stdin,
                                    &mut next_id,
                                    &mut pending,
                                    conv_id,
                                    cwd,
                                    model_value,
                                    effort,
                                    mode,
                                    &mcp_servers,
                                    mcp_capabilities,
                                ).await {
                                    let _ = out.send(AcpEvent::Error {
                                        worker_key: worker_key.clone(),
                                        message: format!(
                                            "Erro no fallback session/new após falha em session/load: {}",
                                            e
                                        ),
                                    });
                                    unexpected_exit = true;
                                    break;
                                }
                            }
                            PendingRpc::Init => {
                                let _ = out.send(AcpEvent::Error {
                                    worker_key: worker_key.clone(),
                                    message: append_stderr_tail(
                                        format!("Erro no initialize ACP: {}", err_msg),
                                        stderr_ring.as_ref(),
                                    ),
                                });
                                unexpected_exit = true;
                                break;
                            }
                            PendingRpc::Prompt { session_id } => {
                                let _ = out.send(AcpEvent::TurnFinished {
                                    session_id,
                                    stop_reason: "error".into(),
                                    total_tokens: None,
                                    error: Some(err_msg),
                                });
                            }
                            _ => {
                                let _ = out.send(AcpEvent::Error {
                                    worker_key: worker_key.clone(),
                                    message: err_msg,
                                });
                            }
                        }
                        continue;
                    }

                    let result = msg.get("result").unwrap_or(&Value::Null);
                    match kind {
                        PendingRpc::Init => {
                            if reconnect_attempts > 0 {
                                prune_stale_pre_init_commands(&mut pre_init_queue, &out);
                            }
                            reconnect_attempts = 0;
                            initialized = true;
                            let (img_cap, emb_cap) = parse_prompt_capabilities(result);
                            supports_image = img_cap;
                            supports_embedded_context = emb_cap;
                            mcp_capabilities = parse_mcp_capabilities(result);
                            let _ = out.send(AcpEvent::Connected {
                                worker_key: worker_key.clone(),
                                supports_image,
                                supports_embedded_context,
                                mcp_capabilities,
                            });
                            let mut pipe_broken = false;
                            while let Some(queued) = pre_init_queue.pop_front() {
                                if dispatch_acp_command(
                                    &worker_key,
                                    queued,
                                    &mut stdin,
                                    &mut next_id,
                                    &mut pending,
                                    &mut pending_rpc_generations,
                                    active_generation,
                                    &out,
                                    supports_image,
                                    supports_embedded_context,
                                    mcp_capabilities,
                                ).await {
                                    pipe_broken = true;
                                    break;
                                }
                            }
                            if pipe_broken {
                                unexpected_exit = true;
                                break;
                            }
                        }
                        PendingRpc::NewSession { conv_id, model_value, effort, mode } => {
                            if let Some(boot) = parse_session_new(conv_id, result) {
                                let sid = boot.session_id.clone();
                                let _ = out.send(AcpEvent::SessionReady(boot));
                                if apply_session_config(
                                    &worker_key,
                                    &mut stdin,
                                    &mut next_id,
                                    &mut pending,
                                    &out,
                                    &sid,
                                    mode,
                                    model_value,
                                    effort,
                                ).await {
                                    unexpected_exit = true;
                                    break;
                                }
                            } else {
                                let _ = out.send(AcpEvent::Error {
                                    worker_key: worker_key.clone(),
                                    message: "Resposta de session/new sem sessionId.".into(),
                                });
                            }
                        }
                        PendingRpc::LoadSession { conv_id, session_id, model_value, effort, mode, .. } => {
                            let boot = parse_session_load(conv_id, &session_id, result);
                            let sid = boot.session_id.clone();
                            let _ = out.send(AcpEvent::SessionReady(boot));
                            if apply_session_config(
                                &worker_key,
                                &mut stdin,
                                &mut next_id,
                                &mut pending,
                                &out,
                                &sid,
                                mode,
                                model_value,
                                effort,
                            ).await {
                                unexpected_exit = true;
                                break;
                            }
                        }
                        PendingRpc::ForkSession { new_conv_id, mode } => {
                            if let Some((cid, sid)) = parse_session_fork(new_conv_id, result) {
                                let _ = out.send(AcpEvent::SessionForked {
                                    new_conv_id: cid,
                                    session_id: sid.clone(),
                                });
                                if apply_session_config(
                                    &worker_key,
                                    &mut stdin,
                                    &mut next_id,
                                    &mut pending,
                                    &out,
                                    &sid,
                                    mode,
                                    None,
                                    None,
                                ).await {
                                    unexpected_exit = true;
                                    break;
                                }
                            } else {
                                let _ = out.send(AcpEvent::Error {
                                    worker_key: worker_key.clone(),
                                    message: "Resposta de session/fork sem sessionId.".into(),
                                });
                            }
                        }
                        PendingRpc::Prompt { session_id } => {
                            let stop_reason = result
                                .get("stopReason")
                                .and_then(Value::as_str)
                                .unwrap_or("end_turn")
                                .to_string();
                            let total_tokens = result
                                .get("usage")
                                .and_then(|u| u.get("totalTokens"))
                                .and_then(Value::as_u64);
                            let _ = out.send(AcpEvent::TurnFinished {
                                session_id,
                                stop_reason,
                                total_tokens,
                                error: None,
                            });
                        }
                        PendingRpc::SetConfig => {}
                    }
                }
            }
        }

        let _ = child.kill().await;
        tokio::task::yield_now().await;
        drop(job);

        if cmd_closed {
            drain_pending_prompts(&mut pending, &out, "Sessão ACP encerrada durante o turno.");
            prune_stale_pre_init_commands(&mut pre_init_queue, &out);
            break 'reconnect;
        }
        if unexpected_exit {
            let reason = append_stderr_tail(
                "Conexão ACP encerrada inesperadamente durante o turno.".into(),
                stderr_ring.as_ref(),
            );
            drain_pending_prompts(&mut pending, &out, &reason);
            prune_stale_pre_init_commands(&mut pre_init_queue, &out);
            if reconnect_attempts >= RECONNECT_BACKOFF_SECS.len() {
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.clone(),
                    message: append_stderr_tail(
                        "Conexão ACP encerrada após 5 tentativas de reconexão.".into(),
                        stderr_ring.as_ref(),
                    ),
                });
                return;
            }
            let delay = RECONNECT_BACKOFF_SECS[reconnect_attempts];
            reconnect_attempts += 1;
            let _ = out.send(AcpEvent::Reconnecting {
                worker_key: worker_key.clone(),
                attempt: reconnect_attempts as u32,
            });
            if sleep_or_closed(&mut cmd_rx, &mut pre_init_queue, delay).await {
                prune_stale_pre_init_commands(&mut pre_init_queue, &out);
                break 'reconnect;
            }
            continue 'reconnect;
        }
        break 'reconnect;
    }
}

fn append_stderr_tail(msg: String, stderr: Option<&process_host::StderrRing>) -> String {
    let Some(ring) = stderr else {
        return msg;
    };
    let tail = ring.snapshot();
    if tail.is_empty() {
        msg
    } else {
        format!("{}\nstderr:\n{}", msg, tail)
    }
}

fn take_valid_permission_rpc(
    pending_rpc_generations: &mut HashMap<String, u64>,
    active_generation: u64,
    rpc_id: u64,
) -> bool {
    let key = rpc_id.to_string();
    match pending_rpc_generations.get(&key).copied() {
        Some(rpc_gen) if rpc_gen == active_generation => {
            pending_rpc_generations.remove(&key);
            true
        }
        _ => false,
    }
}

fn drain_pending_prompts(
    pending: &mut HashMap<u64, PendingRpc>,
    out: &mpsc::UnboundedSender<AcpEvent>,
    reason: &str,
) {
    for (_, kind) in pending.drain() {
        if let PendingRpc::Prompt { session_id } = kind {
            let _ = out.send(AcpEvent::TurnFinished {
                session_id,
                stop_reason: "error".into(),
                total_tokens: None,
                error: Some(reason.to_string()),
            });
        }
    }
}

fn prune_stale_pre_init_commands(
    queue: &mut VecDeque<AcpCommand>,
    out: &mpsc::UnboundedSender<AcpEvent>,
) {
    let old = std::mem::take(queue);
    for cmd in old {
        match cmd {
            AcpCommand::SendPrompt { session_id, .. } => {
                let _ = out.send(AcpEvent::TurnFinished {
                    session_id,
                    stop_reason: "error".into(),
                    total_tokens: None,
                    error: Some("Conexão ACP reiniciada antes do envio do prompt.".into()),
                });
            }
            AcpCommand::ReplyPermission { .. } | AcpCommand::Cancel { .. } => {}
            other => queue.push_back(other),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_acp_command(
    worker_key: &str,
    c: AcpCommand,
    stdin: &mut ChildStdin,
    next_id: &mut u64,
    pending: &mut HashMap<u64, PendingRpc>,
    pending_rpc_generations: &mut HashMap<String, u64>,
    active_generation: u64,
    out: &mpsc::UnboundedSender<AcpEvent>,
    supports_image: bool,
    supports_embedded_context: bool,
    mcp_capabilities: McpCapabilities,
) -> bool {
    match c {
        AcpCommand::EnsureSession { conv_id, cwd, model_value, effort, mode, mcp_servers, .. } => {
            if let Err(e) = send_session_new(
                stdin,
                next_id,
                pending,
                conv_id,
                cwd,
                model_value,
                effort,
                mode,
                &mcp_servers,
                mcp_capabilities,
            ).await {
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro em session/new: {}", e),
                });
                return true;
            }
        }
        AcpCommand::LoadSession { conv_id, session_id, cwd, model_value, effort, mode, mcp_servers, .. } => {
            let id = *next_id;
            *next_id += 1;
            let mcp_json = build_acp_mcp_servers(&mcp_servers, mcp_capabilities);
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/load",
                "params": {
                    "sessionId": session_id,
                    "cwd": cwd.to_string_lossy(),
                    "mcpServers": mcp_json
                }
            });
            pending.insert(id, PendingRpc::LoadSession {
                conv_id,
                session_id,
                cwd,
                model_value,
                effort,
                mode,
                mcp_servers,
            });
            if let Err(e) = write_json(stdin, &req).await {
                pending.remove(&id);
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro em session/load: {}", e),
                });
                return true;
            }
        }
        AcpCommand::ForkSession { new_conv_id, source_session_id, cwd, mode, mcp_servers, .. } => {
            let id = *next_id;
            *next_id += 1;
            let mcp_json = build_acp_mcp_servers(&mcp_servers, mcp_capabilities);
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/fork",
                "params": {
                    "sessionId": source_session_id,
                    "cwd": cwd.to_string_lossy(),
                    "mcpServers": mcp_json
                }
            });
            pending.insert(id, PendingRpc::ForkSession { new_conv_id, mode });
            if let Err(e) = write_json(stdin, &req).await {
                pending.remove(&id);
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro em session/fork: {}", e),
                });
                return true;
            }
        }
        AcpCommand::SetConfig { session_id, config_id, value, .. } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingRpc::SetConfig);
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/set_config_option",
                "params": {
                    "sessionId": session_id,
                    "configId": config_id,
                    "value": value
                }
            });
            if let Err(e) = write_json(stdin, &req).await {
                pending.remove(&id);
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro em session/set_config_option: {}", e),
                });
                return true;
            }
        }
        AcpCommand::SendPrompt { session_id, payload, .. } => {
            let id = *next_id;
            *next_id += 1;
            pending.insert(id, PendingRpc::Prompt { session_id: session_id.clone() });
            let blocks = build_prompt_blocks(&payload, supports_image, supports_embedded_context);
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/prompt",
                "params": {
                    "sessionId": session_id,
                    "prompt": blocks
                }
            });
            if let Err(e) = write_json(stdin, &req).await {
                pending.remove(&id);
                let _ = out.send(AcpEvent::TurnFinished {
                    session_id,
                    stop_reason: "error".into(),
                    total_tokens: None,
                    error: Some(format!("Erro ao enviar prompt: {}", e)),
                });
                return true;
            }
        }
        AcpCommand::ReplyPermission { rpc_id, option_id, .. } => {
            if !take_valid_permission_rpc(pending_rpc_generations, active_generation, rpc_id) {
                return false;
            }
            let outcome = match option_id {
                Some(oid) => json!({ "outcome": "selected", "optionId": oid }),
                None => json!({ "outcome": "cancelled" }),
            };
            let resp = json!({
                "jsonrpc": "2.0",
                "id": rpc_id,
                "result": { "outcome": outcome }
            });
            if let Err(e) = write_json(stdin, &resp).await {
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro ao responder permissão: {}", e),
                });
                return true;
            }
        }
        AcpCommand::Cancel { session_id, .. } => {
            let notif = json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": { "sessionId": session_id }
            });
            if let Err(e) = write_json(stdin, &notif).await {
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro ao cancelar turno: {}", e),
                });
                return true;
            }
        }
        AcpCommand::CloseWorker { .. } => {}
    }
    false
}

async fn sleep_or_closed(
    cmd_rx: &mut mpsc::UnboundedReceiver<AcpCommand>,
    queue: &mut VecDeque<AcpCommand>,
    secs: u64,
) -> bool {
    let sleep = tokio::time::sleep(std::time::Duration::from_secs(secs));
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            msg = cmd_rx.recv() => {
                match msg {
                    None | Some(AcpCommand::CloseWorker { .. }) => return true,
                    Some(c) => queue.push_back(c),
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_session_new(
    stdin: &mut ChildStdin,
    next_id: &mut u64,
    pending: &mut HashMap<u64, PendingRpc>,
    conv_id: usize,
    cwd: PathBuf,
    model_value: Option<String>,
    effort: Option<String>,
    mode: Mode,
    mcp_servers: &[McpServerConfig],
    mcp_capabilities: McpCapabilities,
) -> Result<(), String> {
    let id = *next_id;
    *next_id += 1;
    pending.insert(
        id,
        PendingRpc::NewSession {
            conv_id,
            model_value,
            effort,
            mode,
        },
    );
    let mcp_json = build_acp_mcp_servers(mcp_servers, mcp_capabilities);
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/new",
        "params": {
            "cwd": cwd.to_string_lossy(),
            "mcpServers": mcp_json
        }
    });
    if let Err(e) = write_json(stdin, &req).await {
        pending.remove(&id);
        return Err(e);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_session_config(
    worker_key: &str,
    stdin: &mut ChildStdin,
    next_id: &mut u64,
    pending: &mut HashMap<u64, PendingRpc>,
    out: &mpsc::UnboundedSender<AcpEvent>,
    session_id: &str,
    mode: Mode,
    model_value: Option<String>,
    effort: Option<String>,
) -> bool {
    for (cfg_id, val) in [
        ("mode", Some(mode.acp_id().to_string())),
        ("model", model_value),
        ("thought_level", effort.map(|e| e.to_ascii_lowercase())),
    ] {
        if let Some(v) = val {
            let set_id = *next_id;
            *next_id += 1;
            pending.insert(set_id, PendingRpc::SetConfig);
            let req = json!({
                "jsonrpc": "2.0",
                "id": set_id,
                "method": "session/set_config_option",
                "params": {
                    "sessionId": session_id,
                    "configId": cfg_id,
                    "value": v
                }
            });
            if let Err(e) = write_json(stdin, &req).await {
                pending.remove(&set_id);
                let _ = out.send(AcpEvent::Error {
                    worker_key: worker_key.to_string(),
                    message: format!("Erro ao configurar sessão ({}): {}", cfg_id, e),
                });
                return true;
            }
        }
    }
    false
}

/// Reusable end-to-end single-turn runner over `agy acp --stdio` (used by `--acp-run` verification).
pub async fn run_acp_oneshot_turn(
    cwd: PathBuf,
    prompt: String,
    mode: Mode,
    model_value: Option<&str>,
    effort: Option<&str>,
) -> Result<(String, Vec<WorkStep>), String> {
    let bin = find_agy_binary().ok_or_else(|| "CLI `agy` não encontrada.".to_string())?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(["acp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    process_host::apply_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Falha ao iniciar `agy acp --stdio`: {}", e))?;
    let job = child.id().and_then(process_host::attach_child_pid);
    let stderr_ring = child.stderr.take().map(process_host::spawn_stderr_reader);

    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill().await;
        tokio::task::yield_now().await;
        drop(job);
        return Err(append_stderr_tail("sem stdin".into(), stderr_ring.as_ref()));
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        tokio::task::yield_now().await;
        drop(job);
        return Err(append_stderr_tail("sem stdout".into(), stderr_ring.as_ref()));
    };
    let mut lines = BufReader::new(stdout).lines();

    let result = run_acp_oneshot_io(
        &mut stdin,
        &mut lines,
        &cwd,
        prompt,
        mode,
        model_value,
        effort,
    )
    .await;
    let _ = child.kill().await;
    tokio::task::yield_now().await;
    drop(job);
    result.map_err(|e| append_stderr_tail(e, stderr_ring.as_ref()))
}

async fn run_acp_oneshot_io<W, R>(
    stdin: &mut W,
    lines: &mut tokio::io::Lines<R>,
    cwd: &Path,
    prompt: String,
    mode: Mode,
    model_value: Option<&str>,
    effort: Option<&str>,
) -> Result<(String, Vec<WorkStep>), String>
where
    W: tokio::io::AsyncWrite + Unpin,
    R: tokio::io::AsyncBufRead + Unpin,
{
    // 1. initialize
    write_json(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "tucano-cli-test", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
    )
    .await?;

    // Wait for init response
    loop {
        let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? else {
            return Err("EOF antes de initialize".into());
        };
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if v.get("id").and_then(Value::as_u64) == Some(1) {
                if let Some(err) = v.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Erro em initialize ACP")
                        .to_string();
                    return Err(msg);
                }
                break;
            }
        }
    }

    // 2. session/new
    write_json(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": { "cwd": cwd.to_string_lossy(), "mcpServers": [] }
        }),
    )
    .await?;

    let session_id = loop {
        let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? else {
            return Err("EOF antes de session/new".into());
        };
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if v.get("id").and_then(Value::as_u64) == Some(2) {
                if let Some(err) = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str) {
                    return Err(err.to_string());
                }
                let sid = v
                    .get("result")
                    .and_then(|r| r.get("sessionId"))
                    .and_then(Value::as_str)
                    .ok_or("sessionId ausente")?
                    .to_string();
                break sid;
            }
        }
    };

    // 3. Set mode/model/effort
    let mut next_id = 3u64;
    for (cfg, val) in [
        ("mode", Some(mode.acp_id().to_string())),
        ("model", model_value.map(str::to_string)),
        ("thought_level", effort.map(|s| s.to_ascii_lowercase())),
    ] {
        if let Some(v) = val {
            write_json(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": next_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": session_id, "configId": cfg, "value": v }
                }),
            )
            .await?;
            next_id += 1;
        }
    }

    // 4. Send prompt
    let prompt_id = next_id;
    write_json(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": prompt }]
            }
        }),
    )
    .await?;

    let mut text_acc = String::new();
    let mut steps: HashMap<String, WorkStep> = HashMap::new();
    let mut step_order: Vec<String> = Vec::new();

    loop {
        let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? else {
            return Err("EOF antes da conclusão de session/prompt".into());
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(method) = v.get("method").and_then(Value::as_str) {
            if method == "session/update" {
                if let Some(ev) = parse_session_update(&v) {
                    match ev {
                        AcpEvent::TextDelta { text, .. } => {
                            print!("{}", text);
                            text_acc.push_str(&text);
                        }
                        AcpEvent::ToolUpdate {
                            tool_call_id,
                            step,
                            done,
                            ..
                        } => {
                            if !steps.contains_key(&tool_call_id) {
                                step_order.push(tool_call_id.clone());
                            }
                            if done {
                                eprintln!(
                                    "[tool done] {} {} {}",
                                    step.verb, step.target, step.detail
                                );
                            }
                            steps.insert(tool_call_id, step);
                        }
                        _ => {}
                    }
                }
            } else if method == "session/request_permission" {
                if let Some(req) = parse_permission_request(&v) {
                    let chosen = if !req.is_question && req.warning.is_none() {
                        pick_auto_allow_option(&req.options).map(str::to_string)
                    } else {
                        req.options.first().map(|o| o.option_id.clone())
                    };
                    let outcome = match chosen {
                        Some(oid) => json!({ "outcome": "selected", "optionId": oid }),
                        None => json!({ "outcome": "cancelled" }),
                    };
                    write_json(
                        stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req.rpc_id,
                            "result": { "outcome": outcome }
                        }),
                    )
                    .await?;
                }
            }
            continue;
        }
        if v.get("id").and_then(Value::as_u64) == Some(prompt_id) {
            if let Some(err) = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str) {
                return Err(err.to_string());
            }
            break;
        }
    }

    let ordered: Vec<WorkStep> = step_order
        .into_iter()
        .filter_map(|id| steps.remove(&id))
        .collect();
    Ok((text_acc, ordered))
}

pub fn pick_auto_allow_option(options: &[PermissionOption]) -> Option<&str> {
    const DENY_TOKENS: [&str; 7] = [
        "reject",
        "deny",
        "cancel",
        "block",
        "disallow",
        "recusar",
        "cancelar",
    ];
    let is_denied = |o: &PermissionOption| {
        let kind_l = o.kind.to_ascii_lowercase();
        let id_l = o.option_id.to_ascii_lowercase();
        let name_l = o.name.to_ascii_lowercase();
        DENY_TOKENS
            .iter()
            .any(|tok| kind_l.contains(tok) || id_l.contains(tok) || name_l.contains(tok))
    };

    options
        .iter()
        .find(|o| !is_denied(o) && (o.kind == "allow_once" || o.option_id.contains("allow_once")))
        .or_else(|| {
            options.iter().find(|o| {
                !is_denied(o) && (o.kind.starts_with("allow") || o.option_id.contains("allow"))
            })
        })
        .or_else(|| options.iter().find(|o| !is_denied(o)))
        .map(|o| o.option_id.as_str())
}

async fn write_json<W: tokio::io::AsyncWrite + Unpin>(
    stdin: &mut W,
    value: &Value,
) -> Result<(), String> {
    let mut line = serde_json::to_string(value).map_err(|e| e.to_string())?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stdin.flush().await.map_err(|e| e.to_string())
}

pub fn parse_session_new(conv_id: usize, result: &Value) -> Option<SessionBootstrap> {
    let session_id = result.get("sessionId")?.as_str()?.to_string();
    let tier_name = result
        .get("_meta")
        .and_then(|m| m.get("antigravity"))
        .and_then(|a| a.get("tier"))
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let models = parse_acp_models(result);

    Some(SessionBootstrap {
        conv_id,
        session_id,
        models,
        tier_name,
    })
}

pub fn parse_session_load(
    conv_id: usize,
    fallback_session_id: &str,
    result: &Value,
) -> SessionBootstrap {
    if let Some(boot) = parse_session_new(conv_id, result) {
        return boot;
    }
    let tier_name = result
        .get("_meta")
        .and_then(|m| m.get("antigravity"))
        .and_then(|a| a.get("tier"))
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    SessionBootstrap {
        conv_id,
        session_id: fallback_session_id.to_string(),
        models: parse_acp_models(result),
        tier_name,
    }
}

pub fn parse_session_fork(new_conv_id: usize, result: &Value) -> Option<(usize, String)> {
    let session_id = result
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?
        .to_string();
    Some((new_conv_id, session_id))
}

pub fn should_fallback_load_to_new(rpc_error: &Value) -> bool {
    let message = match rpc_error {
        Value::Object(map) => {
            if map.get("code").and_then(Value::as_i64) == Some(-32002) {
                return true;
            }
            map.get("message").and_then(Value::as_str).unwrap_or("")
        }
        Value::String(s) => s.as_str(),
        _ => return false,
    };
    let msg = message.to_ascii_lowercase();
    msg.contains("not found")
        || msg.contains("unknown session")
        || msg.contains("no such session")
        || msg.contains("invalid session")
        || msg.contains("session does not exist")
}

fn parse_acp_models(result: &Value) -> Vec<AgyModelFamily> {
    let mut families: Vec<AgyModelFamily> = Vec::new();
    let Some(avail) = result
        .get("models")
        .and_then(|m| m.get("availableModels"))
        .and_then(Value::as_array)
    else {
        return families;
    };

    for item in avail {
        let Some(id) = item.get("modelId").and_then(Value::as_str) else {
            continue;
        };
        let label = item.get("name").and_then(Value::as_str).unwrap_or(id);

        let mut family = label.trim().to_string();
        let mut effort = None;
        for eff in ["Low", "Medium", "High", "XHigh"] {
            let suffix = format!(" ({})", eff);
            if let Some(base) = family.strip_suffix(&suffix) {
                family = base.trim().to_string();
                effort = Some(eff.to_string());
                break;
            }
        }

        let acp_value = match &effort {
            Some(e) => id
                .strip_suffix(&format!("-{}", e.to_ascii_lowercase()))
                .unwrap_or(id)
                .to_string(),
            None => id.to_string(),
        };

        let model = AgyModel {
            id: id.to_string(),
            label: label.to_string(),
            family: family.clone(),
            effort,
        };
        if let Some(existing) = families.iter_mut().find(|f| f.name == family) {
            existing.variants.push(model);
        } else {
            families.push(AgyModelFamily {
                name: family,
                acp_value,
                variants: vec![model],
            });
        }
    }

    for fam in &mut families {
        fam.variants.sort_by_key(|m| match m.effort.as_deref() {
            Some("Low") => 0,
            Some("Medium") => 1,
            Some("High") => 2,
            Some("XHigh") => 3,
            Some(_) => 4,
            None => 5,
        });
    }

    families
}

pub fn parse_session_update(msg: &Value) -> Option<AcpEvent> {
    let params = msg.get("params")?;
    let session_id = params.get("sessionId")?.as_str()?.to_string();
    let update = params.get("update")?;
    let kind = update.get("sessionUpdate")?.as_str()?;

    match kind {
        "agent_message_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)?
                .to_string();
            Some(AcpEvent::TextDelta { session_id, text })
        }
        "agent_thought_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)?
                .to_string();
            Some(AcpEvent::ThoughtDelta { session_id, text })
        }
        "tool_call" | "tool_call_update" => {
            let tool_call_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let status = update
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("in_progress");
            let done = matches!(status, "completed" | "failed" | "cancelled");

            let raw_kind = update.get("kind").and_then(Value::as_str).unwrap_or("");
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Ferramenta");
            let raw_input = update.get("rawInput");
            let raw_output = update.get("rawOutput");

            let (verb, badge, target) = normalize_tool_call(raw_kind, title, raw_input);
            let detail = extract_tool_detail(status, raw_output);

            Some(AcpEvent::ToolUpdate {
                session_id,
                tool_call_id,
                step: WorkStep {
                    verb,
                    badge: Some(badge),
                    target,
                    detail,
                },
                done,
            })
        }
        "usage_update" => {
            let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
            let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
            let turn_tokens = update
                .get("_meta")
                .and_then(|m| m.get("antigravity"))
                .and_then(|a| a.get("turnUsage"))
                .and_then(|t| t.get("totalTokens"))
                .and_then(Value::as_u64);
            Some(AcpEvent::UsageUpdate {
                session_id,
                used,
                size,
                turn_tokens,
            })
        }
        _ => None,
    }
}

fn normalize_tool_call(
    raw_kind: &str,
    title: &str,
    raw_input: Option<&Value>,
) -> (String, String, String) {
    let q_arr = raw_input
        .and_then(|v| v.get("questions"))
        .and_then(Value::as_array);
    if title.to_ascii_lowercase().contains("ask_question") || q_arr.is_some() {
        let count = q_arr.map(Vec::len).unwrap_or(1);
        let label = if count == 1 {
            "1 pergunta".into()
        } else {
            format!("{} perguntas", count)
        };
        return ("Perguntou".into(), "ASK".into(), label);
    }

    let verb = match raw_kind {
        "read" => "Leu",
        "edit" | "write" => "Editou",
        "execute" => "Rodou",
        "search" => "Buscou",
        "delete" => "Removeu",
        _ => match title.to_ascii_lowercase().as_str() {
            t if t.contains("read") || t.contains("view") => "Leu",
            t if t.contains("write") => "Criou",
            t if t.contains("edit") || t.contains("replace") => "Editou",
            t if t.contains("run") || t.contains("command") => "Rodou",
            t if t.contains("search") || t.contains("grep") || t.contains("list") => "Buscou",
            _ => "Executou",
        },
    }
    .to_string();

    if let Some(inp) = raw_input {
        for key in ["Path", "path", "TargetFile", "target_file", "file"] {
            if let Some(p) = inp.get(key).and_then(Value::as_str) {
                let path = Path::new(p);
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(p)
                    .to_string();
                return (verb, badge_for(path, false), name);
            }
        }
        for key in ["CommandLine", "command_line", "commandLine", "command"] {
            if let Some(c) = inp.get(key).and_then(Value::as_str) {
                return (verb, "CMD".into(), truncate_one_line(c, 58));
            }
        }
        for key in ["Query", "query", "pattern"] {
            if let Some(q) = inp.get(key).and_then(Value::as_str) {
                return (verb, "FIND".into(), truncate_one_line(q, 50));
            }
        }
    }

    (verb, "TOOL".into(), truncate_one_line(title, 58))
}

fn extract_tool_detail(status: &str, raw_output: Option<&Value>) -> String {
    if let Some(out) = raw_output {
        if let Some(code) = out
            .get("exitCode")
            .or_else(|| out.get("exit_code"))
            .and_then(Value::as_i64)
        {
            return format!("exit {}", code);
        }
        if let Some(text) = out
            .get("combinedOutput")
            .or_else(|| out.get("combined_output"))
            .or_else(|| out.get("stdout"))
            .or_else(|| out.get("output"))
            .and_then(Value::as_str)
        {
            let short = truncate_one_line(text, 56);
            if !short.is_empty() {
                return short;
            }
        }
    }
    match status {
        "completed" => "ok".into(),
        "failed" => "falhou".into(),
        "cancelled" => "cancelado".into(),
        _ => "em andamento...".into(),
    }
}

pub fn parse_ask_questions_from_update(msg: &Value) -> Option<AcpEvent> {
    let params = msg.get("params")?;
    let session_id = params.get("sessionId")?.as_str()?.to_string();
    let update = params.get("update")?;
    let kind = update.get("sessionUpdate")?.as_str()?;
    if !matches!(kind, "tool_call" | "tool_call_update") {
        return None;
    }
    let name = update.get("name").and_then(Value::as_str).unwrap_or("");
    let title = update.get("title").and_then(Value::as_str).unwrap_or("");
    if name != "ask_question" && !title.to_ascii_lowercase().contains("ask_question") {
        return None;
    }
    let tool_call_id = update
        .get("toolCallId")
        .and_then(Value::as_str)
        .unwrap_or("ask_question")
        .to_string();
    let arr = update
        .get("rawInput")
        .and_then(|v| v.get("questions"))
        .or_else(|| update.get("args").and_then(|v| v.get("questions")))
        .and_then(Value::as_array)?;

    let mut questions = Vec::new();
    for item in arr {
        let q_text = item
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if q_text.is_empty() {
            continue;
        }
        let is_multi_select = item
            .get("is_multi_select")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options: Vec<String> = item
            .get("options")
            .and_then(Value::as_array)
            .map(|opts| {
                opts.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !options.is_empty() {
            questions.push(AgentQuestion {
                question: q_text.to_string(),
                options,
                is_multi_select,
            });
        }
    }

    if questions.is_empty() {
        None
    } else {
        Some(AcpEvent::AskQuestions {
            session_id,
            tool_call_id,
            questions,
        })
    }
}

fn parse_numbered_option_line(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("- [")
        .or_else(|| trimmed.strip_prefix("* ["))?;
    let bracket_end = rest.find(']')?;
    let num: usize = rest[..bracket_end].trim().parse().ok()?;
    let text = rest[bracket_end + 1..].trim();
    if text.is_empty() {
        return None;
    }
    Some((num, text.to_string()))
}

pub fn parse_fallback_questions_from_text(text: &str) -> Option<Vec<AgentQuestion>> {
    let mut questions = Vec::new();
    let mut in_fence = false;
    let mut header: Option<String> = None;
    let mut options: Vec<String> = Vec::new();
    let mut expected_num = 1usize;

    let flush = |hdr: &mut Option<String>, opts: &mut Vec<String>, out: &mut Vec<AgentQuestion>| {
        if let Some(q) = hdr.take() {
            if opts.len() >= 2 {
                out.push(AgentQuestion {
                    question: q,
                    options: std::mem::take(opts),
                    is_multi_select: false,
                });
            } else {
                opts.clear();
            }
        } else {
            opts.clear();
        }
    };

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            flush(&mut header, &mut options, &mut questions);
            expected_num = 1;
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.is_empty() {
            if !options.is_empty() {
                flush(&mut header, &mut options, &mut questions);
                expected_num = 1;
            }
            continue;
        }
        if let Some((num, opt_text)) = parse_numbered_option_line(trimmed) {
            if header.is_some() && num == expected_num {
                options.push(opt_text);
                expected_num += 1;
                continue;
            }
            flush(&mut header, &mut options, &mut questions);
            expected_num = 1;
            continue;
        }
        if !options.is_empty() {
            flush(&mut header, &mut options, &mut questions);
            expected_num = 1;
        }
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with('#') {
            header = None;
            continue;
        }
        header = Some(trimmed.to_string());
        expected_num = 1;
    }
    flush(&mut header, &mut options, &mut questions);

    if questions.is_empty() {
        None
    } else {
        Some(questions)
    }
}

pub fn parse_permission_request(msg: &Value) -> Option<PendingPermission> {
    let rpc_id = msg.get("id")?.as_u64()?;
    let params = msg.get("params")?;
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let tc_id = tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_question = tc_id.starts_with("interaction_");
    let title = tool_call
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(if is_question {
            "Pergunta do agente"
        } else {
            "Permissão necessária"
        })
        .to_string();

    let mut options = Vec::new();
    let mut warning: Option<String> = None;

    if let Some(arr) = params.get("options").and_then(Value::as_array) {
        for opt in arr {
            let option_id = opt
                .get("optionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = opt
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&option_id)
                .to_string();
            let kind = opt
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let opt_warn = opt
                .get("_meta")
                .and_then(|m| m.get("agy.security.warning"))
                .and_then(|w| {
                    w.get("message")
                        .or_else(|| w.get("title"))
                        .and_then(Value::as_str)
                })
                .map(str::to_string);
            if warning.is_none() {
                warning = opt_warn.clone();
            }
            if !option_id.is_empty() {
                options.push(PermissionOption {
                    option_id,
                    name,
                    kind,
                    warning: opt_warn,
                });
            }
        }
    }

    Some(PendingPermission {
        rpc_id,
        session_id,
        title,
        is_question,
        warning,
        options,
    })
}

fn truncate_one_line(s: &str, max_chars: usize) -> String {
    let first = s.lines().next().unwrap_or("").trim();
    if first.chars().count() <= max_chars {
        first.to_string()
    } else {
        let mut out: String = first.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_new_with_tier_and_models() {
        let payload = json!({
            "sessionId": "sid-abc",
            "modes": { "currentModeId": "default" },
            "models": {
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)" },
                    { "modelId": "gemini-4-neon-low", "name": "Gemini Neon (Low)" },
                    { "modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)" }
                ]
            },
            "_meta": {
                "antigravity": {
                    "tier": { "name": "Google AI Pro", "id": "g1-pro-tier" }
                }
            }
        });
        let boot = parse_session_new(7, &payload).expect("bootstrap");
        assert_eq!(boot.conv_id, 7);
        assert_eq!(boot.session_id, "sid-abc");
        assert_eq!(boot.tier_name.as_deref(), Some("Google AI Pro"));
        assert_eq!(boot.models.len(), 2);
        assert_eq!(boot.models[0].acp_value, "gemini-4-neon");
        assert_eq!(boot.models[0].variants[0].effort.as_deref(), Some("Low"));
        assert_eq!(boot.models[0].variants[1].effort.as_deref(), Some("High"));
    }

    #[test]
    fn parses_streaming_message_tool_and_usage_updates() {
        let msg = json!({
            "method": "session/update",
            "params": {
                "sessionId": "sid-1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Olá" }
                }
            }
        });
        match parse_session_update(&msg).unwrap() {
            AcpEvent::TextDelta { session_id, text } => {
                assert_eq!(session_id, "sid-1");
                assert_eq!(text, "Olá");
            }
            other => panic!("unexpected {:?}", other),
        }

        let tool = json!({
            "method": "session/update",
            "params": {
                "sessionId": "sid-1",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "kind": "edit",
                    "title": "write_file",
                    "status": "completed",
                    "rawInput": { "Path": "C:\\proj\\landing\\index.html" },
                    "rawOutput": { "combinedOutput": "Created file." }
                }
            }
        });
        match parse_session_update(&tool).unwrap() {
            AcpEvent::ToolUpdate {
                tool_call_id,
                step,
                done,
                ..
            } => {
                assert_eq!(tool_call_id, "tc-1");
                assert!(done);
                assert_eq!(step.verb, "Editou");
                assert_eq!(step.badge.as_deref(), Some("HTML"));
                assert_eq!(step.target, "index.html");
            }
            other => panic!("unexpected {:?}", other),
        }

        let usage = json!({
            "method": "session/update",
            "params": {
                "sessionId": "sid-1",
                "update": {
                    "sessionUpdate": "usage_update",
                    "used": 31695,
                    "size": 1048576,
                    "_meta": { "antigravity": { "turnUsage": { "totalTokens": 31695 } } }
                }
            }
        });
        match parse_session_update(&usage).unwrap() {
            AcpEvent::UsageUpdate {
                used,
                size,
                turn_tokens,
                ..
            } => {
                assert_eq!(used, 31695);
                assert_eq!(size, 1048576);
                assert_eq!(turn_tokens, Some(31695));
            }
            other => panic!("unexpected {:?}", other),
        }
    }

    #[test]
    fn parses_permission_and_question_requests() {
        let normal = json!({
            "id": 9,
            "method": "session/request_permission",
            "params": {
                "sessionId": "sid-1",
                "toolCall": { "toolCallId": "tc-9", "title": "Write index.html" },
                "options": [
                    { "optionId": "allow_once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject", "name": "Reject", "kind": "reject_once" }
                ]
            }
        });
        let req = parse_permission_request(&normal).unwrap();
        assert!(!req.is_question);
        assert!(req.warning.is_none());
        assert_eq!(pick_auto_allow_option(&req.options), Some("allow_once"));

        let question = json!({
            "id": 10,
            "method": "session/request_permission",
            "params": {
                "sessionId": "sid-1",
                "toolCall": { "toolCallId": "interaction_42", "title": "Qual paleta usar?" },
                "options": [
                    { "optionId": "dark", "name": "Escura" },
                    { "optionId": "light", "name": "Clara" }
                ]
            }
        });
        let qreq = parse_permission_request(&question).unwrap();
        assert!(qreq.is_question);

        let warned = json!({
            "id": 11,
            "method": "session/request_permission",
            "params": {
                "sessionId": "sid-1",
                "toolCall": { "toolCallId": "tc-11", "title": "Run rm" },
                "options": [
                    {
                        "optionId": "allow_always",
                        "name": "Allow always",
                        "_meta": { "agy.security.warning": { "message": "Comando destrutivo" } }
                    }
                ]
            }
        });
        let wreq = parse_permission_request(&warned).unwrap();
        assert_eq!(wreq.warning.as_deref(), Some("Comando destrutivo"));
    }

    #[test]
    fn parses_session_fork_response() {
        let ok = json!({
            "sessionId": "fe14b493-b849-4ff3-b374-0782cb21d28a",
            "models": { "availableModels": [] },
            "modes": { "currentModeId": "default" }
        });
        assert_eq!(
            parse_session_fork(42, &ok),
            Some((42, "fe14b493-b849-4ff3-b374-0782cb21d28a".into()))
        );
        assert_eq!(parse_session_fork(42, &json!({})), None);
        assert_eq!(parse_session_fork(42, &json!({ "sessionId": "" })), None);
    }

    #[test]
    fn load_session_fallback_and_bootstrap() {
        assert!(should_fallback_load_to_new(&json!({
            "code": -32002,
            "message": "Session not found"
        })));
        assert!(should_fallback_load_to_new(&json!({
            "code": -32002,
            "message": "resource missing"
        })));
        assert!(should_fallback_load_to_new(&json!("unknown session")));
        assert!(should_fallback_load_to_new(&json!({
            "code": -32000,
            "message": "no such session: sid-123"
        })));
        assert!(should_fallback_load_to_new(&json!("Invalid session ID")));
        assert!(!should_fallback_load_to_new(&json!({
            "code": -32001,
            "message": "unauthorized"
        })));
        assert!(!should_fallback_load_to_new(&json!("invalid cwd")));
        assert!(!should_fallback_load_to_new(&json!({
            "code": -32603,
            "message": "internal error"
        })));
        assert!(!should_fallback_load_to_new(&json!({})));
        assert!(!should_fallback_load_to_new(&Value::Null));

        let omitted_id = json!({
            "models": {
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)" }
                ]
            }
        });
        let boot = parse_session_load(5, "sid-existing", &omitted_id);
        assert_eq!(boot.conv_id, 5);
        assert_eq!(boot.session_id, "sid-existing");
        assert_eq!(boot.models.len(), 1);
    }

    #[test]
    fn stale_permission_rpc_is_rejected_and_removed_after_reply() {
        let mut pending_gens = HashMap::new();
        pending_gens.insert("42".to_string(), 2u64);

        // Wrong worker generation is rejected without removing the entry.
        assert!(!take_valid_permission_rpc(&mut pending_gens, 3, 42));
        assert!(pending_gens.contains_key("42"));

        // Unknown rpc_id is rejected.
        assert!(!take_valid_permission_rpc(&mut pending_gens, 2, 99));

        // Matching generation succeeds once and consumes the entry.
        assert!(take_valid_permission_rpc(&mut pending_gens, 2, 42));
        assert!(!take_valid_permission_rpc(&mut pending_gens, 2, 42));
        assert!(pending_gens.is_empty());
    }

    #[test]
    fn builds_multimodal_prompt_blocks_and_parses_capabilities() {
        let init = json!({
            "agentCapabilities": {
                "promptCapabilities": { "image": true, "embeddedContext": true },
                "mcpCapabilities": { "http": true }
            }
        });
        assert_eq!(parse_prompt_capabilities(&init), (true, true));
        assert_eq!(parse_prompt_capabilities(&json!({})), (false, false));
        assert_eq!(
            parse_mcp_capabilities(&init),
            McpCapabilities { http: true, sse: false }
        );
        assert_eq!(
            parse_mcp_capabilities(&json!({
                "agent_capabilities": { "mcp_capabilities": { "http": false, "sse": true } }
            })),
            McpCapabilities { http: false, sse: true }
        );
        assert_eq!(parse_mcp_capabilities(&json!({})), McpCapabilities::default());

        let payload = PromptPayload {
            text: "Explique este erro".into(),
            images: vec![PromptImage {
                name: "print.png".into(),
                mime_type: "image/png".into(),
                data_base64: "AAAA".into(),
            }],
            resources: vec![PromptResource {
                uri: "file:///C:/repo/src/main.rs".into(),
                rel_path: "src/main.rs".into(),
                text: "fn main() {}".into(),
            }],
        };

        let blocks_full = build_prompt_blocks(&payload, true, true);
        assert_eq!(blocks_full.len(), 3);
        assert_eq!(blocks_full[0]["type"], "image");
        assert_eq!(blocks_full[0]["mimeType"], "image/png");
        assert_eq!(blocks_full[1]["type"], "resource");
        assert_eq!(blocks_full[1]["resource"]["uri"], "file:///C:/repo/src/main.rs");
        assert_eq!(blocks_full[2]["type"], "text");

        let blocks_fallback = build_prompt_blocks(&payload, false, false);
        assert_eq!(blocks_fallback.len(), 3);
        assert_eq!(blocks_fallback[0]["type"], "text");
        assert!(blocks_fallback[0]["text"].as_str().unwrap().contains("print.png"));
        assert_eq!(blocks_fallback[1]["type"], "text");
        assert!(blocks_fallback[1]["text"].as_str().unwrap().contains("src/main.rs"));
    }

    #[test]
    fn pick_auto_allow_skips_deny_and_cancel_before_allow_always() {
        let opts = vec![
            PermissionOption {
                option_id: "cancel".into(),
                name: "Cancelar".into(),
                kind: "cancel".into(),
                warning: None,
            },
            PermissionOption {
                option_id: "deny".into(),
                name: "Recusar".into(),
                kind: "deny".into(),
                warning: None,
            },
            PermissionOption {
                option_id: "allow_always".into(),
                name: "Allow always".into(),
                kind: "allow_always".into(),
                warning: None,
            },
        ];
        assert_eq!(pick_auto_allow_option(&opts), Some("allow_always"));

        let only_deny = vec![
            PermissionOption {
                option_id: "cancel".into(),
                name: "Cancelar".into(),
                kind: "cancel".into(),
                warning: None,
            },
            PermissionOption {
                option_id: "block".into(),
                name: "Block".into(),
                kind: "block".into(),
                warning: None,
            },
        ];
        assert_eq!(pick_auto_allow_option(&only_deny), None);
    }

    #[test]
    fn acp_router_recovers_closed_worker_and_late_binary() {
        let mut bin_opt: Option<PathBuf> = None;
        let mut workers: HashMap<String, mpsc::UnboundedSender<AcpCommand>> = HashMap::new();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let mut spawned_rxs: Vec<mpsc::UnboundedReceiver<AcpCommand>> = Vec::new();

        // Missing binary emits Error + TurnFinished instead of parking.
        handle_acp_router_command(
            AcpCommand::SendPrompt {
                worker_key: MAIN_WORKER.into(),
                session_id: "s1".into(),
                payload: PromptPayload {
                    text: "oi".into(),
                    images: vec![],
                    resources: vec![],
                },
            },
            &mut bin_opt,
            &mut workers,
            &ev_tx,
            || None,
            |_k, _b, rx, _tx| spawned_rxs.push(rx),
        );
        assert!(matches!(ev_rx.try_recv(), Ok(AcpEvent::Error { .. })));
        assert!(matches!(
            ev_rx.try_recv(),
            Ok(AcpEvent::TurnFinished { ref error, .. }) if error.is_some()
        ));
        assert!(workers.is_empty());

        // Late binary discovery spawns worker and routes command.
        handle_acp_router_command(
            AcpCommand::Cancel {
                worker_key: MAIN_WORKER.into(),
                session_id: "s1".into(),
            },
            &mut bin_opt,
            &mut workers,
            &ev_tx,
            || Some(PathBuf::from("agy.exe")),
            |_k, _b, rx, _tx| spawned_rxs.push(rx),
        );
        assert_eq!(spawned_rxs.len(), 1);
        assert!(matches!(spawned_rxs[0].try_recv(), Ok(AcpCommand::Cancel { .. })));

        // Drop first worker receiver to simulate dead worker, then resend command.
        spawned_rxs.clear();
        handle_acp_router_command(
            AcpCommand::Cancel {
                worker_key: MAIN_WORKER.into(),
                session_id: "s2".into(),
            },
            &mut bin_opt,
            &mut workers,
            &ev_tx,
            || Some(PathBuf::from("agy.exe")),
            |_k, _b, rx, _tx| spawned_rxs.push(rx),
        );
        assert_eq!(spawned_rxs.len(), 1);
        assert!(matches!(
            spawned_rxs[0].try_recv(),
            Ok(AcpCommand::Cancel { ref session_id, .. }) if session_id == "s2"
        ));
    }

    #[test]
    fn drains_pending_prompts_and_prunes_stale_pre_init_commands() {
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let mut pending = HashMap::new();
        pending.insert(1, PendingRpc::Init);
        pending.insert(
            2,
            PendingRpc::Prompt {
                session_id: "sid-live".into(),
            },
        );
        drain_pending_prompts(&mut pending, &ev_tx, "disconnected");
        assert!(pending.is_empty());
        match ev_rx.try_recv().unwrap() {
            AcpEvent::TurnFinished {
                session_id,
                stop_reason,
                error,
                ..
            } => {
                assert_eq!(session_id, "sid-live");
                assert_eq!(stop_reason, "error");
                assert_eq!(error.as_deref(), Some("disconnected"));
            }
            other => panic!("unexpected {:?}", other),
        }

        let mut queue = VecDeque::new();
        queue.push_back(AcpCommand::ReplyPermission {
            worker_key: MAIN_WORKER.into(),
            rpc_id: 99,
            option_id: Some("allow".into()),
        });
        queue.push_back(AcpCommand::Cancel {
            worker_key: MAIN_WORKER.into(),
            session_id: "sid-old".into(),
        });
        queue.push_back(AcpCommand::SendPrompt {
            worker_key: MAIN_WORKER.into(),
            session_id: "sid-old".into(),
            payload: PromptPayload {
                text: "stale".into(),
                images: vec![],
                resources: vec![],
            },
        });
        queue.push_back(AcpCommand::EnsureSession {
            worker_key: MAIN_WORKER.into(),
            conv_id: 1,
            cwd: PathBuf::from("."),
            model_value: None,
            effort: None,
            mode: Mode::Auto,
            mcp_servers: Vec::new(),
        });
        prune_stale_pre_init_commands(&mut queue, &ev_tx);
        assert_eq!(queue.len(), 1);
        assert!(matches!(queue.front(), Some(AcpCommand::EnsureSession { .. })));
        assert!(matches!(
            ev_rx.try_recv(),
            Ok(AcpEvent::TurnFinished { ref session_id, .. }) if session_id == "sid-old"
        ));
    }

    #[tokio::test]
    async fn oneshot_turn_fails_on_init_error_and_premature_eof() {
        // 1. initialize JSON-RPC error
        let (client_io, server_io) = tokio::io::duplex(4096);
        let (r, mut w) = tokio::io::split(client_io);
        let mut lines = BufReader::new(r).lines();

        tokio::spawn(async move {
            let (sr, mut sw) = tokio::io::split(server_io);
            let mut s_lines = BufReader::new(sr).lines();
            let _ = s_lines.next_line().await;
            let _ = sw
                .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32600,\"message\":\"init falhou\"}}\n")
                .await;
        });

        let err = run_acp_oneshot_io(&mut w, &mut lines, Path::new("."), "hi".into(), Mode::Auto, None, None)
            .await
            .unwrap_err();
        assert_eq!(err, "init falhou");

        // 2. premature EOF mid-prompt
        let (client_io2, server_io2) = tokio::io::duplex(4096);
        let (r2, mut w2) = tokio::io::split(client_io2);
        let mut lines2 = BufReader::new(r2).lines();

        tokio::spawn(async move {
            let (sr, mut sw) = tokio::io::split(server_io2);
            let mut s_lines = BufReader::new(sr).lines();
            let _ = s_lines.next_line().await; // initialize
            let _ = sw
                .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n")
                .await;
            let _ = s_lines.next_line().await; // session/new
            let _ = sw
                .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"s-1\"}}\n")
                .await;
            let _ = s_lines.next_line().await; // set_config_option(mode)
            let _ = s_lines.next_line().await; // session/prompt
            // Drop halves before sending prompt response -> EOF
        });

        let eof_err = run_acp_oneshot_io(&mut w2, &mut lines2, Path::new("."), "hi".into(), Mode::Auto, None, None)
            .await
            .unwrap_err();
        assert!(eof_err.contains("EOF"));
    }

    #[test]
    fn parses_ask_question_tool_call_from_agy_acp() {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "763db451-0180-440e-bf9a-97d318ecd70d",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "call_8566237963570538225",
                    "name": "ask_question",
                    "status": "in_progress",
                    "kind": "other",
                    "title": "Run ask_question",
                    "rawInput": {
                        "questions": [
                            {
                                "is_multi_select": false,
                                "options": ["Red", "Blue"],
                                "question": "What is your favorite color?"
                            },
                            {
                                "is_multi_select": true,
                                "options": ["Cheese", "Olives"],
                                "question": "Which toppings would you like?"
                            }
                        ]
                    }
                }
            }
        });

        let ev = parse_ask_questions_from_update(&msg).expect("should parse ask_question");
        match ev {
            AcpEvent::AskQuestions {
                session_id,
                tool_call_id,
                questions,
            } => {
                assert_eq!(session_id, "763db451-0180-440e-bf9a-97d318ecd70d");
                assert_eq!(tool_call_id, "call_8566237963570538225");
                assert_eq!(questions.len(), 2);
                assert!(!questions[0].is_multi_select);
                assert_eq!(questions[0].options, vec!["Red", "Blue"]);
                assert!(questions[1].is_multi_select);
                assert_eq!(questions[1].options, vec!["Cheese", "Olives"]);
            }
            other => panic!("unexpected event: {:?}", other),
        }

        // Also check tool_call normalization
        let step_ev = parse_session_update(&msg).expect("should parse tool_call");
        match step_ev {
            AcpEvent::ToolUpdate { step, .. } => {
                assert_eq!(step.verb, "Perguntou");
                assert_eq!(step.badge.as_deref(), Some("ASK"));
                assert_eq!(step.target, "2 perguntas");
            }
            other => panic!("unexpected event: {:?}", other),
        }

        // Non-ask_question tool_call returns None
        let other_tc = json!({
            "method": "session/update",
            "params": {
                "sessionId": "sid",
                "update": {
                    "sessionUpdate": "tool_call",
                    "name": "read_file",
                    "title": "Read file"
                }
            }
        });
        assert!(parse_ask_questions_from_update(&other_tc).is_none());
    }

    #[test]
    fn parses_fallback_numbered_questions_and_ignores_regular_lists() {
        let calc_text = "\nQual formato/tecnologia você prefere para a calculadora?\n\
- [1] (Recommended) App Web standalone (HTML/CSS/JS em arquivo único)\n\
- [2] CLI ou GUI em Python\n\
- [3] Funcionalidade integrada dentro do app Tucano (Rust/iced)\n\
- [4] Binário/exemplo standalone em Rust\n\n\
Qual nível de funcionalidades você deseja?\n\
- [1] (Recommended) Científica/completa (básicas + %, potência, raiz, histórico)\n\
- [2] Básica (soma, subtração, multiplicação, divisão)\n";

        let qs = parse_fallback_questions_from_text(calc_text).expect("should parse fallback");
        assert_eq!(qs.len(), 2);
        assert_eq!(qs[0].options.len(), 4);
        assert_eq!(qs[1].options.len(), 2);
        assert!(!qs[0].is_multi_select);

        // Regular markdown bullet lists must NOT trigger the question bar
        let regular_list = "Itens alterados:\n- item 1\n- item 2\n\nPassos:\n- abrir\n- fechar\n";
        assert!(parse_fallback_questions_from_text(regular_list).is_none());

        // Numbered list inside a fenced code block must NOT trigger
        let fenced = "Exemplo:\n```md\nPergunta?\n- [1] Um\n- [2] Dois\n```\n";
        assert!(parse_fallback_questions_from_text(fenced).is_none());

        // Only 1 option is not a valid choice question
        let single_opt = "Pergunta?\n- [1] Única opção\n";
        assert!(parse_fallback_questions_from_text(single_opt).is_none());
    }

    #[test]
    fn pending_questions_toggle_other_and_format_prompt() {
        assert_eq!(
            split_recommended_prefix("(Recommended) App Web"),
            ("App Web", true)
        );
        assert_eq!(
            split_recommended_prefix("(Recomendado) Básica"),
            ("Básica", true)
        );
        assert_eq!(split_recommended_prefix("Python"), ("Python", false));

        let mut pq = PendingQuestions::new(
            "tc-1".into(),
            "sid-1".into(),
            Some(10),
            vec![
                AgentQuestion {
                    question: "Qual formato?".into(),
                    options: vec!["(Recommended) Web".into(), "Python".into()],
                    is_multi_select: false,
                },
                AgentQuestion {
                    question: "Quais extras?".into(),
                    options: vec!["Histórico".into(), "Teclado".into()],
                    is_multi_select: true,
                },
            ],
        );
        assert!(!pq.can_submit());
        assert_eq!(pq.answered_count(), 0);

        // Single select replaces previous and clears "other"
        pq.set_other_text(0, "CLI em Go".into());
        assert!(pq.is_question_answered(0));
        pq.toggle_option(0, 0);
        assert_eq!(pq.selected[0], vec![0]);
        assert!(!pq.other_selected[0]);

        // Next unanswered jumps to Q2 (index 1)
        assert_eq!(pq.next_unanswered_after(0), Some(1));

        // Multi select toggles and combines with "Outro..."
        pq.toggle_option(1, 0);
        pq.toggle_option(1, 1);
        pq.toggle_option(1, 0); // deselect Histórico
        pq.set_other_text(1, "Modo escuro".into());
        assert_eq!(pq.selected[1], vec![1]);
        assert_eq!(pq.answered_count(), 2);
        assert!(pq.can_submit());
        assert_eq!(pq.next_unanswered_after(1), None);

        let prompt = pq.format_answers_prompt();
        assert_eq!(
            prompt,
            "1. Qual formato?\nResposta: Web\n\n2. Quais extras?\nResposta: Teclado, Modo escuro"
        );
    }
}
