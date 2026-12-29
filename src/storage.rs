//! Local JSON persistence for Tucano state using pure `serde_json` (no derive dependency).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::mcp::{server_from_storage_json, server_to_storage_json, McpServerConfig};
use crate::scheduler::{task_from_storage_json, task_to_storage_json, ScheduledTask};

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

pub fn save_state_to(path: &Path, state: &PersistedState) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Falha ao criar diretório de estado '{}': {}", parent.display(), e))?;
    }

    let payload = serde_json::to_string_pretty(&state_to_json(state))
        .map_err(|e| format!("Falha ao serializar estado: {}", e))?;
    let bytes = payload.as_bytes();

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state.json");
    let tmp_name = format!("{}.{}.{}.tmp", base_name, std::process::id(), nanos);
    let tmp_path = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };

    {
        let mut file = File::create(&tmp_path).map_err(|e| {
            format!("Falha ao criar arquivo temporário '{}': {}", tmp_path.display(), e)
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

pub fn load_state_from(path: &Path) -> Result<PersistedState, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Falha ao ler estado de '{}': {}", path.display(), e))?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("JSON de estado inválido em '{}': {}", path.display(), e))?;
    state_from_json(&value)
}

fn state_to_json(state: &PersistedState) -> Value {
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
            let messages: Vec<Value> = c
                .messages
                .iter()
                .map(|m| {
                    json!({
                        "role": m.role,
                        "mode": m.mode,
                        "text": m.text,
                        "created": m.created,
                    })
                })
                .collect();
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

    json!({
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
    })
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
}
