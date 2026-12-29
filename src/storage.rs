//! Local JSON persistence for Tucano state using pure `serde_json` (no derive dependency).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::mcp::{server_from_storage_json, server_to_storage_json, McpServerConfig};
use crate::scheduler::{task_from_storage_json, task_to_storage_json, ScheduledTask};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedWorkStep {
    pub verb: String,
    pub badge: Option<String>,
    pub target: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PersistedWorkLog {
    pub seconds: f32,
    pub steps: Vec<PersistedWorkStep>,
    pub tool_ids: Vec<String>,
    pub thought: String,
    pub expanded: bool,
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedMessage {
    pub role: String,
    pub mode: String,
    pub text: String,
    pub created: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedConversation {
    pub id: usize,
    pub project_id: usize,
    pub agy_conversation_id: Option<String>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub title: String,
    pub created: String,
    pub updated_at: Option<i64>,
    pub pinned: bool,
    pub messages: Vec<PersistedMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedProject {
    pub id: usize,
    pub name: String,
    pub path: String,
    pub expanded: bool,
}

pub const DEFAULT_PANEL_WIDTH: f32 = 520.0;
pub const MIN_PANEL_WIDTH: f32 = 360.0;
pub const MAX_PANEL_WIDTH: f32 = 920.0;

pub fn clamp_panel_width(width: f32) -> f32 {
    if !width.is_finite() {
        return DEFAULT_PANEL_WIDTH;
    }
    width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PersistedState {
    pub version: u32,
    pub theme_mode: String,
    pub mode: String,
    pub selected_family_name: Option<String>,
    pub selected_effort: Option<String>,
    pub lsp_enabled: bool,
    pub panel_width: f32,
    pub mcp_servers: Vec<McpServerConfig>,
    pub scheduled_tasks: Vec<ScheduledTask>,
    pub projects: Vec<PersistedProject>,
    pub active_project_id: usize,
    pub conversations: Vec<PersistedConversation>,
    pub active_conversation_id: usize,
}

pub fn default_state_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("Tucano").join("state.json");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".tucano").join("state.json");
    }
    PathBuf::from("state.json")
}

pub fn conversations_dir(state_path: &Path) -> PathBuf {
    match state_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join("conversations"),
        None => PathBuf::from("conversations"),
    }
}

fn conversation_jsonl_path(state_path: &Path, conv_id: usize) -> PathBuf {
    conversations_dir(state_path).join(format!("{}.jsonl", conv_id))
}

#[allow(dead_code)]
pub fn save_state_to(path: &Path, state: &PersistedState) -> Result<(), String> {
    write_state_json_atomic(path, state, false)
}

pub fn save_state_incremental(
    state_path: &Path,
    state: &PersistedState,
    dirty_conv_ids: &[usize],
) -> Result<(), String> {
    let write_all = dirty_conv_ids.is_empty();
    for conv in &state.conversations {
        let target = conversation_jsonl_path(state_path, conv.id);
        if write_all || dirty_conv_ids.contains(&conv.id) || !target.exists() {
            save_conversation_jsonl(state_path, conv.id, &conv.messages)?;
        }
    }
    write_state_json_atomic(state_path, state, true)
}

pub fn save_conversation_jsonl(
    state_path: &Path,
    conv_id: usize,
    messages: &[PersistedMessage],
) -> Result<(), String> {
    save_conversation_jsonl_with_work(state_path, conv_id, messages, &[])
}

pub fn save_conversation_jsonl_with_work(
    state_path: &Path,
    conv_id: usize,
    messages: &[PersistedMessage],
    work_logs: &[(usize, PersistedWorkLog)],
) -> Result<(), String> {
    let mut work_map: HashMap<usize, &PersistedWorkLog> = HashMap::with_capacity(work_logs.len());
    for (idx, work) in work_logs {
        work_map.insert(*idx, work);
    }

    let mut payload = String::new();
    for (idx, msg) in messages.iter().enumerate() {
        let mut entry = json!({
            "role": msg.role,
            "mode": msg.mode,
            "text": msg.text,
            "created": msg.created,
        });
        if let Some(work) = work_map.get(&idx) {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("work".into(), work_log_to_json(work));
            }
        }
        let line = serde_json::to_string(&entry).map_err(|e| {
            format!(
                "Falha ao serializar mensagem {} da conversa {}: {}",
                idx, conv_id, e
            )
        })?;
        payload.push_str(&line);
        payload.push('\n');
    }

    let target = conversation_jsonl_path(state_path, conv_id);
    write_file_atomic(&target, payload.as_bytes())
}

pub fn load_conversation_jsonl(
    state_path: &Path,
    conv_id: usize,
) -> Result<Option<Vec<PersistedMessage>>, String> {
    load_conversation_jsonl_with_work(state_path, conv_id)
        .map(|opt| opt.map(|entries| entries.into_iter().map(|(msg, _)| msg).collect()))
}

pub type PersistedMessageWithWork = (PersistedMessage, Option<PersistedWorkLog>);

pub fn load_conversation_jsonl_with_work(
    state_path: &Path,
    conv_id: usize,
) -> Result<Option<Vec<PersistedMessageWithWork>>, String> {
    let target = conversation_jsonl_path(state_path, conv_id);
    if !target.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&target).map_err(|e| {
        format!(
            "Falha ao ler histórico JSONL da conversa {} em '{}': {}",
            conv_id,
            target.display(),
            e
        )
    })?;
    let mut entries = Vec::new();
    for (line_idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|e| {
            format!(
                "Linha {} inválida no JSONL '{}': {}",
                line_idx + 1,
                target.display(),
                e
            )
        })?;
        let obj = value.as_object().ok_or_else(|| {
            format!(
                "Linha {} deve ser um objeto JSON em '{}'.",
                line_idx + 1,
                target.display()
            )
        })?;
        let msg = PersistedMessage {
            role: req_string(obj, "role")?,
            mode: req_string(obj, "mode")?,
            text: req_string(obj, "text")?,
            created: req_string(obj, "created")?,
        };
        let work = match obj.get("work") {
            None | Some(Value::Null) => None,
            Some(w) => Some(work_log_from_json(w, line_idx, &target)?),
        };
        entries.push((msg, work));
    }
    Ok(Some(entries))
}

pub fn delete_conversation_jsonl(state_path: &Path, conv_id: usize) {
    let target = conversation_jsonl_path(state_path, conv_id);
    let _ = fs::remove_file(target);
}

pub fn load_state_with_jsonl(state_path: &Path) -> Result<PersistedState, String> {
    let mut state = load_state_from(state_path)?;
    for conv in &mut state.conversations {
        if let Some(messages) = load_conversation_jsonl(state_path, conv.id)? {
            conv.messages = messages;
        }
    }
    Ok(state)
}

fn unique_temp_path(path: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state.json");
    let tmp_name = format!("{}.{}.{}.tmp", base_name, std::process::id(), nanos);
    match path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}

fn write_bytes_to_temp(path: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Falha ao criar diretório de estado '{}': {}",
                parent.display(),
                e
            )
        })?;
    }
    let tmp_path = unique_temp_path(path);
    {
        let mut file = File::create(&tmp_path).map_err(|e| {
            format!(
                "Falha ao criar arquivo temporário '{}': {}",
                tmp_path.display(),
                e
            )
        })?;
        if let Err(e) = file.write_all(bytes).and_then(|()| file.flush()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao gravar arquivo temporário '{}': {}",
                tmp_path.display(),
                e
            ));
        }
        let _ = file.sync_all();
    }
    Ok(tmp_path)
}

fn write_state_json_atomic(
    path: &Path,
    state: &PersistedState,
    jsonl_mode: bool,
) -> Result<(), String> {
    let payload = serde_json::to_string_pretty(&state_to_json_with_mode(state, jsonl_mode))
        .map_err(|e| format!("Falha ao serializar estado: {}", e))?;
    let bytes = payload.as_bytes();
    let tmp_path = write_bytes_to_temp(path, bytes)?;

    let mut bak_os = path.as_os_str().to_os_string();
    bak_os.push(".bak");
    let bak_path = PathBuf::from(bak_os);
    let had_valid_existing = path.exists() && load_state_from(path).is_ok();
    let backup_ok = if had_valid_existing {
        fs::copy(path, &bak_path).is_ok()
    } else {
        false
    };

    if fs::rename(&tmp_path, path).is_ok() {
        return Ok(());
    }

    // Windows atomic replace fallback: only remove target when we have a verified backup.
    if path.exists() {
        if had_valid_existing && !backup_ok {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao criar backup '{}' antes de substituir '{}'.",
                bak_path.display(),
                path.display()
            ));
        }
        if let Err(e) = fs::remove_file(path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao substituir '{}' (arquivo em uso?): {}",
                path.display(),
                e
            ));
        }
        if fs::rename(&tmp_path, path).is_ok() {
            return Ok(());
        }
        if backup_ok {
            let _ = fs::copy(&bak_path, path);
        }
    }

    let write_res = fs::write(path, bytes)
        .map_err(|e| format!("Falha ao gravar estado em '{}': {}", path.display(), e));
    let _ = fs::remove_file(&tmp_path);
    write_res
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp_path = write_bytes_to_temp(path, bytes)?;

    if fs::rename(&tmp_path, path).is_ok() {
        return Ok(());
    }

    // Windows replace fallback using a transient backup file to avoid losing existing history.
    if path.exists() {
        let mut bak_os = path.as_os_str().to_os_string();
        bak_os.push(".bak");
        let bak_path = PathBuf::from(bak_os);
        let backup_ok = fs::copy(path, &bak_path).is_ok();
        if !backup_ok {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao criar backup temporário antes de substituir '{}'.",
                path.display()
            ));
        }
        if let Err(e) = fs::remove_file(path) {
            let _ = fs::remove_file(&bak_path);
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Falha ao substituir '{}' (arquivo em uso?): {}",
                path.display(),
                e
            ));
        }
        if fs::rename(&tmp_path, path).is_ok() {
            let _ = fs::remove_file(&bak_path);
            return Ok(());
        }
        let _ = fs::copy(&bak_path, path);
        let _ = fs::remove_file(&bak_path);
    }

    let write_res = fs::write(path, bytes)
        .map_err(|e| format!("Falha ao gravar arquivo '{}': {}", path.display(), e));
    let _ = fs::remove_file(&tmp_path);
    write_res
}

fn work_log_to_json(work: &PersistedWorkLog) -> Value {
    let steps: Vec<Value> = work
        .steps
        .iter()
        .map(|s| {
            json!({
                "verb": s.verb,
                "badge": s.badge,
                "target": s.target,
                "detail": s.detail,
            })
        })
        .collect();
    let seconds = if work.seconds.is_finite() {
        work.seconds as f64
    } else {
        0.0
    };
    json!({
        "seconds": seconds,
        "steps": steps,
        "tool_ids": work.tool_ids,
        "thought": work.thought,
        "expanded": work.expanded,
        "tokens": work.tokens,
    })
}

fn work_log_from_json(
    value: &Value,
    line_idx: usize,
    path: &Path,
) -> Result<PersistedWorkLog, String> {
    let obj = value.as_object().ok_or_else(|| {
        format!(
            "Campo 'work' deve ser um objeto na linha {} de '{}'.",
            line_idx + 1,
            path.display()
        )
    })?;
    let seconds = match obj.get("seconds") {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(n)) => n.as_f64().map(|v| v as f32).ok_or_else(|| {
            format!(
                "Campo 'work.seconds' inválido na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            )
        })?,
        Some(_) => {
            return Err(format!(
                "Campo 'work.seconds' deve ser número na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            ));
        }
    };
    let mut steps = Vec::new();
    match obj.get("steps") {
        None | Some(Value::Null) => {}
        Some(Value::Array(arr)) => {
            steps.reserve(arr.len());
            for (step_idx, item) in arr.iter().enumerate() {
                let s = item.as_object().ok_or_else(|| {
                    format!(
                        "Item 'work.steps[{}]' deve ser objeto na linha {} de '{}'.",
                        step_idx,
                        line_idx + 1,
                        path.display()
                    )
                })?;
                steps.push(PersistedWorkStep {
                    verb: req_string(s, "verb")?,
                    badge: opt_string(s, "badge")?,
                    target: req_string(s, "target")?,
                    detail: req_string(s, "detail")?,
                });
            }
        }
        Some(_) => {
            return Err(format!(
                "Campo 'work.steps' deve ser array na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            ));
        }
    }
    let mut tool_ids = Vec::new();
    match obj.get("tool_ids") {
        None | Some(Value::Null) => {}
        Some(Value::Array(arr)) => {
            tool_ids.reserve(arr.len());
            for (t_idx, item) in arr.iter().enumerate() {
                let id = item.as_str().ok_or_else(|| {
                    format!(
                        "Item 'work.tool_ids[{}]' deve ser string na linha {} de '{}'.",
                        t_idx,
                        line_idx + 1,
                        path.display()
                    )
                })?;
                tool_ids.push(id.to_string());
            }
        }
        Some(_) => {
            return Err(format!(
                "Campo 'work.tool_ids' deve ser array na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            ));
        }
    }
    let thought = opt_string(obj, "thought")?.unwrap_or_default();
    let expanded = opt_bool(obj, "expanded", false)?;
    let tokens = match obj.get("tokens") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => Some(n.as_u64().ok_or_else(|| {
            format!(
                "Campo 'work.tokens' deve ser inteiro positivo na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            )
        })?),
        Some(_) => {
            return Err(format!(
                "Campo 'work.tokens' deve ser inteiro ou null na linha {} de '{}'.",
                line_idx + 1,
                path.display()
            ));
        }
    };
    Ok(PersistedWorkLog {
        seconds,
        steps,
        tool_ids,
        thought,
        expanded,
        tokens,
    })
}

pub fn load_state_from(path: &Path) -> Result<PersistedState, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Falha ao ler estado de '{}': {}", path.display(), e))?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("JSON de estado inválido em '{}': {}", path.display(), e))?;
    state_from_json(&value)
}

fn state_to_json_with_mode(state: &PersistedState, jsonl_mode: bool) -> Value {
    let projects: Vec<Value> = state
        .projects
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "path": p.path,
                "expanded": p.expanded,
            })
        })
        .collect();

    let conversations: Vec<Value> = state
        .conversations
        .iter()
        .map(|c| {
            let messages: Vec<Value> = if jsonl_mode {
                Vec::new()
            } else {
                c.messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": m.role,
                            "mode": m.mode,
                            "text": m.text,
                            "created": m.created,
                        })
                    })
                    .collect()
            };
            json!({
                "id": c.id,
                "project_id": c.project_id,
                "agy_conversation_id": c.agy_conversation_id,
                "worktree_path": c.worktree_path,
                "worktree_branch": c.worktree_branch,
                "title": c.title,
                "created": c.created,
                "updated_at": c.updated_at,
                "pinned": c.pinned,
                "messages": messages,
            })
        })
        .collect();

    let mcp_servers: Vec<Value> = state
        .mcp_servers
        .iter()
        .map(server_to_storage_json)
        .collect();
    let scheduled_tasks: Vec<Value> = state
        .scheduled_tasks
        .iter()
        .map(task_to_storage_json)
        .collect();

    let mut root = json!({
        "version": state.version,
        "theme_mode": state.theme_mode,
        "mode": state.mode,
        "selected_family_name": state.selected_family_name,
        "selected_effort": state.selected_effort,
        "lsp_enabled": state.lsp_enabled,
        "panel_width": clamp_panel_width(state.panel_width),
        "mcp_servers": mcp_servers,
        "scheduled_tasks": scheduled_tasks,
        "projects": projects,
        "active_project_id": state.active_project_id,
        "conversations": conversations,
        "active_conversation_id": state.active_conversation_id,
    });
    if jsonl_mode {
        if let Some(obj) = root.as_object_mut() {
            obj.insert("storage_mode".into(), json!("jsonl"));
        }
    }
    root
}

fn state_from_json(value: &Value) -> Result<PersistedState, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "Raiz do estado deve ser um objeto JSON.".to_string())?;

    let version_u64 = req_u64(obj, "version")?;
    let version = u32::try_from(version_u64)
        .map_err(|_| format!("Campo 'version' fora do intervalo u32: {}", version_u64))?;

    let theme_mode = req_string(obj, "theme_mode")?;
    let mode = req_string(obj, "mode")?;
    let selected_family_name = opt_string(obj, "selected_family_name")?;
    let selected_effort = opt_string(obj, "selected_effort")?;
    let lsp_enabled = obj
        .get("lsp_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let panel_width = obj
        .get("panel_width")
        .and_then(Value::as_f64)
        .map(|v| clamp_panel_width(v as f32))
        .unwrap_or(DEFAULT_PANEL_WIDTH);
    let mut mcp_servers = Vec::new();
    if let Some(raw_mcp) = obj.get("mcp_servers").and_then(Value::as_array) {
        for (idx, item) in raw_mcp.iter().enumerate() {
            mcp_servers.push(server_from_storage_json(item, idx)?);
        }
    }
    let mut scheduled_tasks = Vec::new();
    if let Some(raw_tasks) = obj.get("scheduled_tasks").and_then(Value::as_array) {
        for (idx, item) in raw_tasks.iter().enumerate() {
            scheduled_tasks.push(task_from_storage_json(item, idx)?);
        }
    }
    let active_project_id = req_usize(obj, "active_project_id")?;
    let active_conversation_id = req_usize(obj, "active_conversation_id")?;

    let raw_projects = obj
        .get("projects")
        .and_then(Value::as_array)
        .ok_or_else(|| "Campo obrigatório 'projects' ausente ou inválido.".to_string())?;
    let mut projects = Vec::with_capacity(raw_projects.len());
    for (idx, item) in raw_projects.iter().enumerate() {
        let p = item
            .as_object()
            .ok_or_else(|| format!("Projeto no índice {} deve ser um objeto.", idx))?;
        projects.push(PersistedProject {
            id: req_usize(p, "id")?,
            name: req_string(p, "name")?,
            path: req_string(p, "path")?,
            expanded: req_bool(p, "expanded")?,
        });
    }

    let raw_conversations = obj
        .get("conversations")
        .and_then(Value::as_array)
        .ok_or_else(|| "Campo obrigatório 'conversations' ausente ou inválido.".to_string())?;
    let mut conversations = Vec::with_capacity(raw_conversations.len());
    for (idx, item) in raw_conversations.iter().enumerate() {
        let c = item
            .as_object()
            .ok_or_else(|| format!("Conversa no índice {} deve ser um objeto.", idx))?;
        let raw_messages = c
            .get("messages")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Campo 'messages' ausente ou inválido na conversa {}.", idx))?;
        let mut messages = Vec::with_capacity(raw_messages.len());
        for (m_idx, m_item) in raw_messages.iter().enumerate() {
            let m = m_item.as_object().ok_or_else(|| {
                format!("Mensagem {} da conversa {} deve ser um objeto.", m_idx, idx)
            })?;
            messages.push(PersistedMessage {
                role: req_string(m, "role")?,
                mode: req_string(m, "mode")?,
                text: req_string(m, "text")?,
                created: req_string(m, "created")?,
            });
        }
        conversations.push(PersistedConversation {
            id: req_usize(c, "id")?,
            project_id: req_usize(c, "project_id")?,
            agy_conversation_id: opt_string(c, "agy_conversation_id")?,
            worktree_path: opt_string(c, "worktree_path")?,
            worktree_branch: opt_string(c, "worktree_branch")?,
            title: req_string(c, "title")?,
            created: req_string(c, "created")?,
            updated_at: opt_i64(c, "updated_at")?,
            pinned: opt_bool(c, "pinned", false)?,
            messages,
        });
    }

    Ok(PersistedState {
        version,
        theme_mode,
        mode,
        selected_family_name,
        selected_effort,
        lsp_enabled,
        panel_width,
        mcp_servers,
        scheduled_tasks,
        projects,
        active_project_id,
        conversations,
        active_conversation_id,
    })
}

fn req_string(obj: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("Campo obrigatório '{}' ausente ou não é string.", key))
}

fn opt_string(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("Campo opcional '{}' deve ser string ou null.", key)),
    }
}

fn req_u64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<u64, String> {
    obj.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("Campo obrigatório '{}' ausente ou não é inteiro positivo.", key))
}

fn req_usize(obj: &serde_json::Map<String, Value>, key: &str) -> Result<usize, String> {
    let n = req_u64(obj, key)?;
    usize::try_from(n).map_err(|_| format!("Campo '{}' fora do intervalo usize: {}", key, n))
}

fn req_bool(obj: &serde_json::Map<String, Value>, key: &str) -> Result<bool, String> {
    obj.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("Campo obrigatório '{}' ausente ou não é booleano.", key))
}

fn opt_i64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<i64>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("Campo opcional '{}' deve ser inteiro i64.", key)),
        Some(_) => Err(format!("Campo opcional '{}' deve ser inteiro ou null.", key)),
    }
}

fn opt_bool(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    default: bool,
) -> Result<bool, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("Campo opcional '{}' deve ser booleano ou null.", key)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("tucano-storage-test-{}-{}-{}", label, std::process::id(), nanos))
    }

    #[test]
    fn roundtrip_save_load_state() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("nested").join("state.json");

        let state = PersistedState {
            version: 2,
            theme_mode: "dark".into(),
            mode: "auto".into(),
            selected_family_name: Some("Gemini Neon".into()),
            selected_effort: Some("High".into()),
            lsp_enabled: false,
            panel_width: 640.0,
            mcp_servers: vec![
                McpServerConfig {
                    id: 1,
                    name: "filesystem".into(),
                    enabled: true,
                    transport: crate::mcp::McpTransport::Stdio {
                        command: "npx".into(),
                        args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
                        env: vec![crate::mcp::McpKeyValue {
                            name: "NODE_ENV".into(),
                            value: "production".into(),
                        }],
                    },
                },
                McpServerConfig {
                    id: 2,
                    name: "vercel".into(),
                    enabled: false,
                    transport: crate::mcp::McpTransport::Http {
                        url: "https://mcp.vercel.com".into(),
                        headers: vec![crate::mcp::McpKeyValue {
                            name: "Authorization".into(),
                            value: "Bearer test".into(),
                        }],
                    },
                },
            ],
            scheduled_tasks: vec![ScheduledTask {
                id: 1,
                name: "Resumo diário".into(),
                project_id: 1,
                prompt: "Resuma o git status".into(),
                cron_expr: "0 9 * * 1-5".into(),
                mode: "auto".into(),
                enabled: true,
                last_run: None,
                last_status: None,
                last_conversation_id: None,
                last_triggered_minute: None,
            }],
            projects: vec![
                PersistedProject {
                    id: 1,
                    name: "Tucano".into(),
                    path: "C:\\proj\\Tucano".into(),
                    expanded: true,
                },
                PersistedProject {
                    id: 2,
                    name: "Outro".into(),
                    path: "C:\\proj\\Outro".into(),
                    expanded: false,
                },
            ],
            active_project_id: 1,
            conversations: vec![PersistedConversation {
                id: 10,
                project_id: 1,
                agy_conversation_id: Some("7f82617c-ece4-4ee9-8129-e1f33eaf6b4d".into()),
                worktree_path: Some("C:\\wt\\tucano\\feat-a".into()),
                worktree_branch: Some("tucano/feat-a".into()),
                title: "Implementar persistência".into(),
                created: "2026-12-27T01:00:00Z".into(),
                updated_at: Some(1_766_797_212),
                pinned: true,
                messages: vec![
                    PersistedMessage {
                        role: "user".into(),
                        mode: "auto".into(),
                        text: "Salve as conversas localmente.".into(),
                        created: "2026-12-27T01:00:05Z".into(),
                    },
                    PersistedMessage {
                        role: "agent".into(),
                        mode: "auto".into(),
                        text: "Implementado em src/storage.rs.".into(),
                        created: "2026-12-27T01:00:12Z".into(),
                    },
                ],
            }],
            active_conversation_id: 10,
        };

        save_state_to(&path, &state).expect("first save");
        let loaded = load_state_from(&path).expect("load after first save");
        assert_eq!(loaded, state);

        // Overwrite existing file to verify atomic replace path on Windows.
        let mut updated = state.clone();
        updated.theme_mode = "light".into();
        updated.selected_family_name = None;
        updated.selected_effort = None;
        updated.conversations[0].agy_conversation_id = None;
        save_state_to(&path, &updated).expect("overwrite save");
        let reloaded = load_state_from(&path).expect("load after overwrite");
        assert_eq!(reloaded, updated);

        // Prior valid state must be backed up to state.json.bak.
        let bak_path = PathBuf::from(format!("{}.bak", path.display()));
        assert!(bak_path.exists(), "backup file should exist after overwrite");
        let backed_up = load_state_from(&bak_path).expect("load backup");
        assert_eq!(backed_up, state);

        let leftover_tmp = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!leftover_tmp, "temp files should be cleaned up");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_and_corrupt_files_return_err() {
        let dir = unique_temp_dir("errors");
        let missing = dir.join("does-not-exist.json");
        assert!(load_state_from(&missing).is_err());

        fs::create_dir_all(&dir).expect("create temp dir");
        let corrupt = dir.join("corrupt.json");
        fs::write(&corrupt, "{ not valid json").expect("write corrupt");
        assert!(load_state_from(&corrupt).is_err());

        let incomplete = dir.join("incomplete.json");
        fs::write(&incomplete, r#"{"version": 1}"#).expect("write incomplete");
        assert!(load_state_from(&incomplete).is_err());

        let legacy_v06 = dir.join("legacy.json");
        fs::write(
            &legacy_v06,
            r#"{
                "version": 1,
                "theme_mode": "dark",
                "mode": "auto",
                "selected_family_name": null,
                "selected_effort": null,
                "projects": [{"id": 1, "name": "P", "path": "C:\\P", "expanded": true}],
                "active_project_id": 1,
                "conversations": [{
                    "id": 1,
                    "project_id": 1,
                    "agy_conversation_id": null,
                    "title": "Antiga",
                    "created": "2026-12-26T00:00:00Z",
                    "messages": []
                }],
                "active_conversation_id": 1
            }"#,
        )
        .expect("write legacy");
        let loaded = load_state_from(&legacy_v06).expect("load legacy v0.6");
        assert!(loaded.lsp_enabled);
        assert_eq!(loaded.panel_width, DEFAULT_PANEL_WIDTH);
        assert!(loaded.mcp_servers.is_empty());
        assert!(loaded.scheduled_tasks.is_empty());
        assert_eq!(loaded.conversations[0].worktree_path, None);
        assert_eq!(loaded.conversations[0].worktree_branch, None);
        assert_eq!(loaded.conversations[0].updated_at, None);
        assert!(!loaded.conversations[0].pinned);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_v2_state_without_pinned_or_updated_at_fields() {
        let dir = unique_temp_dir("compat_v2_sidebar");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("state_v2_old.json");
        fs::write(
            &path,
            r#"{
                "version": 2,
                "theme_mode": "dark",
                "mode": "auto",
                "selected_family_name": null,
                "selected_effort": null,
                "lsp_enabled": true,
                "mcp_servers": [],
                "scheduled_tasks": [],
                "projects": [{"id": 1, "name": "Tucano", "path": "C:\\Tucano", "expanded": true}],
                "active_project_id": 1,
                "conversations": [
                    {
                        "id": 1,
                        "project_id": 1,
                        "agy_conversation_id": null,
                        "worktree_path": null,
                        "worktree_branch": null,
                        "title": "Sem novos campos",
                        "created": "2026-12-27T10:00:00Z",
                        "messages": []
                    },
                    {
                        "id": 2,
                        "project_id": 1,
                        "agy_conversation_id": null,
                        "worktree_path": null,
                        "worktree_branch": null,
                        "title": "Campos nulos",
                        "created": "2026-12-27T11:00:00Z",
                        "updated_at": null,
                        "pinned": null,
                        "messages": []
                    }
                ],
                "active_conversation_id": 1
            }"#,
        )
        .expect("write v2 compat state");

        let loaded = load_state_from(&path).expect("load v2 without pinned/updated_at");
        assert_eq!(loaded.conversations.len(), 2);
        assert_eq!(loaded.conversations[0].updated_at, None);
        assert!(!loaded.conversations[0].pinned);
        assert_eq!(loaded.conversations[1].updated_at, None);
        assert!(!loaded.conversations[1].pinned);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panel_width_clamp_and_storage_bounds() {
        assert_eq!(clamp_panel_width(100.0), MIN_PANEL_WIDTH);
        assert_eq!(clamp_panel_width(360.0), 360.0);
        assert_eq!(clamp_panel_width(520.0), 520.0);
        assert_eq!(clamp_panel_width(920.0), 920.0);
        assert_eq!(clamp_panel_width(1400.0), MAX_PANEL_WIDTH);
        assert_eq!(clamp_panel_width(f32::NAN), DEFAULT_PANEL_WIDTH);
        assert_eq!(clamp_panel_width(f32::INFINITY), DEFAULT_PANEL_WIDTH);

        let dir = unique_temp_dir("panel_width_bounds");
        fs::create_dir_all(&dir).expect("create temp dir");

        let too_small = dir.join("small.json");
        fs::write(
            &too_small,
            r#"{
                "version": 2,
                "theme_mode": "dark",
                "mode": "auto",
                "panel_width": 120,
                "projects": [{"id": 1, "name": "P", "path": "C:\\P", "expanded": true}],
                "active_project_id": 1,
                "conversations": [],
                "active_conversation_id": 1
            }"#,
        )
        .expect("write small");
        assert_eq!(
            load_state_from(&too_small).expect("load small").panel_width,
            MIN_PANEL_WIDTH
        );

        let too_large = dir.join("large.json");
        fs::write(
            &too_large,
            r#"{
                "version": 2,
                "theme_mode": "dark",
                "mode": "auto",
                "panel_width": 2500.5,
                "projects": [{"id": 1, "name": "P", "path": "C:\\P", "expanded": true}],
                "active_project_id": 1,
                "conversations": [],
                "active_conversation_id": 1
            }"#,
        )
        .expect("write large");
        assert_eq!(
            load_state_from(&too_large).expect("load large").panel_width,
            MAX_PANEL_WIDTH
        );

        let _ = fs::remove_dir_all(&dir);
    }

    fn sample_state_with_two_conversations() -> PersistedState {
        PersistedState {
            version: 2,
            theme_mode: "dark".into(),
            mode: "auto".into(),
            selected_family_name: None,
            selected_effort: None,
            lsp_enabled: true,
            panel_width: DEFAULT_PANEL_WIDTH,
            mcp_servers: Vec::new(),
            scheduled_tasks: Vec::new(),
            projects: vec![PersistedProject {
                id: 1,
                name: "Tucano".into(),
                path: "C:\\proj\\Tucano".into(),
                expanded: true,
            }],
            active_project_id: 1,
            conversations: vec![
                PersistedConversation {
                    id: 1,
                    project_id: 1,
                    agy_conversation_id: None,
                    worktree_path: None,
                    worktree_branch: None,
                    title: "Primeira".into(),
                    created: "2026-12-28T10:00:00Z".into(),
                    updated_at: Some(1_766_900_000),
                    pinned: false,
                    messages: vec![
                        PersistedMessage {
                            role: "user".into(),
                            mode: "auto".into(),
                            text: "Olá\nsegunda linha".into(),
                            created: "2026-12-28T10:00:01Z".into(),
                        },
                        PersistedMessage {
                            role: "agent".into(),
                            mode: "auto".into(),
                            text: "Resposta da conversa 1.".into(),
                            created: "2026-12-28T10:00:02Z".into(),
                        },
                    ],
                },
                PersistedConversation {
                    id: 2,
                    project_id: 1,
                    agy_conversation_id: None,
                    worktree_path: None,
                    worktree_branch: None,
                    title: "Segunda".into(),
                    created: "2026-12-28T10:05:00Z".into(),
                    updated_at: Some(1_766_900_300),
                    pinned: true,
                    messages: vec![PersistedMessage {
                        role: "user".into(),
                        mode: "plan".into(),
                        text: "Planejar refatoração.".into(),
                        created: "2026-12-28T10:05:01Z".into(),
                    }],
                },
            ],
            active_conversation_id: 1,
        }
    }

    #[test]
    fn migrates_legacy_v2_state_to_jsonl_and_restores_all_messages() {
        let dir = unique_temp_dir("jsonl_migrate");
        let path = dir.join("state.json");
        let original = sample_state_with_two_conversations();

        // Start from legacy v2 inline state.json (no conversations/ directory yet).
        save_state_to(&path, &original).expect("save legacy v2");
        assert!(!conversations_dir(&path).exists());

        // Fallback load before migration reads inline messages cleanly.
        let before = load_state_with_jsonl(&path).expect("load legacy inline via jsonl loader");
        assert_eq!(before, original);

        // Passing empty dirty_conv_ids migrates every conversation to <id>.jsonl.
        save_state_incremental(&path, &original, &[]).expect("migrate to jsonl");

        let conv1_file = conversations_dir(&path).join("1.jsonl");
        let conv2_file = conversations_dir(&path).join("2.jsonl");
        assert!(conv1_file.exists(), "1.jsonl should be created");
        assert!(conv2_file.exists(), "2.jsonl should be created");

        // Slim state.json must declare storage_mode="jsonl" and empty inline messages.
        let raw = fs::read_to_string(&path).expect("read slim state.json");
        let val: Value = serde_json::from_str(&raw).expect("parse slim state.json");
        assert_eq!(val.get("storage_mode").and_then(Value::as_str), Some("jsonl"));
        for conv in val
            .get("conversations")
            .and_then(Value::as_array)
            .expect("conversations array")
        {
            assert_eq!(
                conv.get("messages").and_then(Value::as_array).map(Vec::len),
                Some(0),
                "inline messages should be emptied in slim state.json"
            );
        }

        // Pre-write backup keeps the prior inline v2 state.json.
        let bak_path = PathBuf::from(format!("{}.bak", path.display()));
        assert_eq!(load_state_from(&bak_path).expect("load backup"), original);

        // Hydrated load restores every message from the JSONL files.
        let restored = load_state_with_jsonl(&path).expect("load hydrated state");
        assert_eq!(restored, original);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn incremental_save_only_rewrites_dirty_and_missing_conversations() {
        let dir = unique_temp_dir("jsonl_incremental");
        let path = dir.join("state.json");
        let mut state = sample_state_with_two_conversations();

        save_state_incremental(&path, &state, &[]).expect("initial jsonl save");

        let conv2_file = conversations_dir(&path).join("2.jsonl");

        // Append a trailing blank line marker to conv2 so we can verify deterministically
        // that incremental save does not rewrite non-dirty existing JSONL files.
        let mut untouched_raw = fs::read_to_string(&conv2_file).expect("read conv2");
        untouched_raw.push('\n');
        fs::write(&conv2_file, &untouched_raw).expect("mark conv2");

        // Mutate conv1 (dirty) and conv2 (intentionally omitted from dirty list),
        // and add conv3 (missing .jsonl must still be created).
        state.conversations[0].messages.push(PersistedMessage {
            role: "user".into(),
            mode: "auto".into(),
            text: "Nova mensagem em 1.".into(),
            created: "2026-12-28T10:10:00Z".into(),
        });
        state.conversations[1].messages.push(PersistedMessage {
            role: "agent".into(),
            mode: "plan".into(),
            text: "Não deveria ser gravada agora.".into(),
            created: "2026-12-28T10:11:00Z".into(),
        });
        state.conversations.push(PersistedConversation {
            id: 3,
            project_id: 1,
            agy_conversation_id: None,
            worktree_path: None,
            worktree_branch: None,
            title: "Nova".into(),
            created: "2026-12-28T10:12:00Z".into(),
            updated_at: Some(1_766_900_720),
            pinned: false,
            messages: vec![PersistedMessage {
                role: "user".into(),
                mode: "auto".into(),
                text: "Conversa 3 recém-criada.".into(),
                created: "2026-12-28T10:12:01Z".into(),
            }],
        });

        save_state_incremental(&path, &state, &[1]).expect("incremental save dirty=[1]");

        // Dirty conv1 updated.
        let conv1_loaded = load_conversation_jsonl(&path, 1)
            .expect("load conv1")
            .expect("conv1 exists");
        assert_eq!(conv1_loaded.len(), 3);
        assert_eq!(conv1_loaded[2].text, "Nova mensagem em 1.");

        // Non-dirty conv2 left completely untouched (byte-for-byte identical).
        let conv2_after = fs::read_to_string(&conv2_file).expect("read conv2 after");
        assert_eq!(conv2_after, untouched_raw);
        let conv2_loaded = load_conversation_jsonl(&path, 2)
            .expect("load conv2")
            .expect("conv2 exists");
        assert_eq!(conv2_loaded.len(), 1);

        // Missing conv3 created automatically.
        let conv3_loaded = load_conversation_jsonl(&path, 3)
            .expect("load conv3")
            .expect("conv3 exists");
        assert_eq!(conv3_loaded.len(), 1);
        assert_eq!(conv3_loaded[0].text, "Conversa 3 recém-criada.");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jsonl_with_work_log_roundtrip_and_corruption_handling() {
        let dir = unique_temp_dir("jsonl_work");
        let path = dir.join("state.json");

        assert_eq!(
            load_conversation_jsonl(&path, 99).expect("missing returns Ok(None)"),
            None
        );

        let messages = vec![
            PersistedMessage {
                role: "user".into(),
                mode: "auto".into(),
                text: "Analise src/storage.rs".into(),
                created: "2026-12-28T12:00:00Z".into(),
            },
            PersistedMessage {
                role: "agent".into(),
                mode: "auto".into(),
                text: "Concluído\ncom detalhes.".into(),
                created: "2026-12-28T12:00:05Z".into(),
            },
        ];
        let work = PersistedWorkLog {
            seconds: 4.25,
            steps: vec![
                PersistedWorkStep {
                    verb: "Leu".into(),
                    badge: Some("RS".into()),
                    target: "src/storage.rs".into(),
                    detail: "712 linhas".into(),
                },
                PersistedWorkStep {
                    verb: "Editou".into(),
                    badge: None,
                    target: "src/storage.rs".into(),
                    detail: "JSONL".into(),
                },
            ],
            tool_ids: vec!["call-1".into(), "call-2".into()],
            thought: "Separar histórico por conversa.".into(),
            expanded: true,
            tokens: Some(1540),
        };

        save_conversation_jsonl_with_work(&path, 7, &messages, &[(1, work.clone())])
            .expect("save jsonl with work");

        // Append blank lines to ensure loader skips them cleanly.
        let jsonl_path = conversations_dir(&path).join("7.jsonl");
        let mut raw = fs::read_to_string(&jsonl_path).expect("read 7.jsonl");
        raw.push_str("\n   \n");
        fs::write(&jsonl_path, raw).expect("append blank lines");

        let loaded_with_work = load_conversation_jsonl_with_work(&path, 7)
            .expect("load with work")
            .expect("7.jsonl exists");
        assert_eq!(loaded_with_work.len(), 2);
        assert_eq!(loaded_with_work[0].0, messages[0]);
        assert_eq!(loaded_with_work[0].1, None);
        assert_eq!(loaded_with_work[1].0, messages[1]);
        assert_eq!(loaded_with_work[1].1.as_ref(), Some(&work));

        let loaded_msgs = load_conversation_jsonl(&path, 7)
            .expect("load messages only")
            .expect("7.jsonl exists");
        assert_eq!(loaded_msgs, messages);

        // Corrupted line must return Err.
        fs::write(&jsonl_path, "{corrupted json\n").expect("write corrupt jsonl");
        assert!(load_conversation_jsonl(&path, 7).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_conversation_jsonl_removes_existing_and_ignores_missing() {
        let dir = unique_temp_dir("jsonl_delete");
        let path = dir.join("state.json");

        // Deleting a missing file must not panic or error.
        delete_conversation_jsonl(&path, 42);

        let msgs = vec![PersistedMessage {
            role: "user".into(),
            mode: "auto".into(),
            text: "Temporária".into(),
            created: "2026-12-28T13:00:00Z".into(),
        }];
        save_conversation_jsonl(&path, 42, &msgs).expect("save 42.jsonl");
        let jsonl_path = conversations_dir(&path).join("42.jsonl");
        assert!(jsonl_path.exists());

        delete_conversation_jsonl(&path, 42);
        assert!(!jsonl_path.exists());

        // Second delete is also a clean no-op.
        delete_conversation_jsonl(&path, 42);

        let _ = fs::remove_dir_all(&dir);
    }
}
