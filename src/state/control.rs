use std::path::PathBuf;

use iced::Task;

use super::*;

fn normalize_display_path(p: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(s) = p.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                if !rest.starts_with(r"UNC\") {
                    return PathBuf::from(rest);
                }
            }
        }
    }
    p
}

impl TucanoApp {
    fn is_path_inside_workspaces(&self, canon_file: &std::path::Path) -> bool {
        let mut roots: Vec<PathBuf> = self.projects.iter().map(|p| p.path.clone()).collect();
        for conv in &self.conversations {
            if let Some(wt) = &conv.worktree_path {
                roots.push(wt.clone());
            }
        }
        roots.push(self.active_cwd());

        roots.into_iter().any(|root| {
            std::fs::canonicalize(root)
                .map(|canon_root| canon_file.starts_with(&canon_root))
                .unwrap_or(false)
        })
    }

    pub(super) fn handle_control_request(&mut self, req: crate::control::ControlRequest) -> Task<Message> {
        use serde_json::{json, Value};

        let mut task = Task::none();
        let result: Result<Value, String> = match req.method.as_str() {
            "status" => {
                let active_proj = self.active_project().map(|p| {
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "path": p.path.to_string_lossy(),
                    })
                });
                let active_conv = self.active_conversation().map(|c| {
                    let rt = self.runtimes.get(&c.id);
                    json!({
                        "id": c.id,
                        "project_id": c.project_id,
                        "title": c.title,
                        "message_count": c.messages.len(),
                        "running": rt.is_some_and(|r| r.running),
                        "worktree_path": c.worktree_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                        "worktree_branch": c.worktree_branch,
                        "pending_permission": rt.and_then(|r| r.pending_permission.as_ref()).map(|p| json!({
                            "rpc_id": p.rpc_id,
                            "title": p.title,
                            "options": p.options.iter().map(|o| json!({ "option_id": o.option_id, "name": o.name, "kind": o.kind })).collect::<Vec<_>>(),
                        })),
                    })
                });
                let editor_tabs: Vec<Value> = self
                    .editor_tabs
                    .iter()
                    .map(|t| {
                        json!({
                            "id": t.id,
                            "name": t.name,
                            "path": t.path.to_string_lossy(),
                            "dirty": t.dirty,
                            "active": self.active_editor_tab == Some(t.id),
                        })
                    })
                    .collect();
                Ok(json!({
                    "pid": std::process::id(),
                    "acp_connected": self.acp_connected,
                    "page": format!("{:?}", self.page),
                    "panel_open": self.panel_open,
                    "panel_tab": format!("{:?}", self.panel_tab),
                    "mode": self.mode.acp_id(),
                    "model": self.selected_family().map(|f| f.name.clone()),
                    "effort": self.agy_selected_effort,
                    "cwd": self.active_cwd().to_string_lossy(),
                    "active_project": active_proj,
                    "active_conversation": active_conv,
                    "editor_tabs": editor_tabs,
                }))
            }
            "list_projects" => {
                let projects: Vec<Value> = self
                    .projects
                    .iter()
                    .map(|p| {
                        let convs: Vec<Value> = self
                            .conversations
                            .iter()
                            .filter(|c| c.project_id == p.id)
                            .map(|c| {
                                json!({
                                    "id": c.id,
                                    "title": c.title,
                                    "active": c.id == self.active_conversation_id,
                                    "running": self.runtimes.get(&c.id).is_some_and(|r| r.running),
                                    "message_count": c.messages.len(),
                                    "worktree_branch": c.worktree_branch,
                                })
                            })
                            .collect();
                        json!({
                            "id": p.id,
                            "name": p.name,
                            "path": p.path.to_string_lossy(),
                            "active": p.id == self.active_project_id,
                            "conversations": convs,
                        })
                    })
                    .collect();
                Ok(json!({ "projects": projects }))
            }
            "open_project" => {
                let raw_path = req
                    .params
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if raw_path.is_empty() {
                    Err("Parâmetro 'path' é obrigatório.".into())
                } else {
                    let path = PathBuf::from(raw_path);
                    if !path.is_dir() {
                        Err(format!("Pasta não encontrada: '{}'", path.display()))
                    } else if let Some(existing) = self.projects.iter().find(|p| p.path == path) {
                        let id = existing.id;
                        task = self.update(Message::SelectProject(id));
                        Ok(json!({
                            "project_id": id,
                            "conversation_id": self.active_conversation_id,
                            "created": false,
                            "path": path.to_string_lossy(),
                        }))
                    } else {
                        let id = self.alloc_id();
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Projeto")
                            .to_string();
                        self.projects.push(Project {
                            id,
                            name: name.clone(),
                            path: path.clone(),
                            expanded: true,
                        });
                        let conv_id = self.create_new_conversation(id);
                        task = self.switch_to_conversation(conv_id, true);
                        self.persist_state();
                        Ok(json!({
                            "project_id": id,
                            "name": name,
                            "conversation_id": conv_id,
                            "created": true,
                            "path": path.to_string_lossy(),
                        }))
                    }
                }
            }
            "new_conversation" => {
                let proj_id = req
                    .params
                    .get("project_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(self.active_project_id);
                if !self.projects.iter().any(|p| p.id == proj_id) {
                    Err(format!("Projeto {} não encontrado.", proj_id))
                } else {
                    self.active_project_id = proj_id;
                    let conv_id = self.create_new_conversation(proj_id);
                    task = self.switch_to_conversation(conv_id, true);
                    Ok(json!({ "project_id": proj_id, "conversation_id": conv_id }))
                }
            }
            "select_conversation" => {
                let Some(conv_id) = req
                    .params
                    .get("conversation_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                else {
                    let _ = req.reply_tx.send(Err("Parâmetro 'conversation_id' obrigatório.".into()));
                    return Task::none();
                };
                if !self.conversations.iter().any(|c| c.id == conv_id) {
                    Err(format!("Conversa {} não encontrada.", conv_id))
                } else {
                    task = self.switch_to_conversation(conv_id, true);
                    Ok(json!({ "conversation_id": conv_id, "project_id": self.active_project_id }))
                }
            }
            "send_prompt" => {
                let prompt = req
                    .params
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if prompt.is_empty() {
                    Err("Parâmetro 'prompt' não pode estar vazio.".into())
                } else {
                    let target_cid = if let Some(conv_id) = req
                        .params
                        .get("conversation_id")
                        .and_then(Value::as_u64)
                        .map(|v| v as usize)
                    {
                        if !self.conversations.iter().any(|c| c.id == conv_id) {
                            let _ = req.reply_tx.send(Err(format!("Conversa {} não encontrada.", conv_id)));
                            return Task::none();
                        }
                        if conv_id != self.active_conversation_id {
                            task = self.switch_to_conversation(conv_id, true);
                        }
                        conv_id
                    } else {
                        self.active_conversation_id
                    };
                    self.page = Page::Conversation;
                    self.close_all_overlays();
                    let queued = if self.runtimes.get(&target_cid).is_some_and(|r| r.running) {
                        self.runtimes
                            .entry(target_cid)
                            .or_default()
                            .queued_prompts
                            .push_back(prompt.to_string());
                        true
                    } else {
                        let dispatch_task = self.dispatch_prompt_for_conv(
                            target_cid,
                            prompt.to_string(),
                            Vec::new(),
                            Vec::new(),
                        );
                        task = Task::batch([task, dispatch_task]);
                        false
                    };
                    let running = self.runtimes.get(&target_cid).is_some_and(|r| r.running);
                    Ok(json!({
                        "conversation_id": target_cid,
                        "running": running,
                        "sent": true,
                        "queued": queued,
                    }))
                }
            }
            "get_messages" => {
                let cid = req
                    .params
                    .get("conversation_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(self.active_conversation_id);
                let limit = req
                    .params
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(50)
                    .clamp(1, 200);
                if let Some(conv) = self.conversations.iter().find(|c| c.id == cid) {
                    let rt = self.runtimes.get(&cid);
                    let start = conv.messages.len().saturating_sub(limit);
                    let msgs: Vec<Value> = conv.messages[start..]
                        .iter()
                        .map(|m| {
                            json!({
                                "id": m.id,
                                "role": match m.role {
                                    Role::User => "user",
                                    Role::Agent => "agent",
                                },
                                "mode": m.mode.acp_id(),
                                "text": m.text,
                                "streaming": m.streaming,
                                "steps": m.work.as_ref().map(|w| w.steps.len()).unwrap_or(0),
                                "created": m.created.to_rfc3339(),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "conversation_id": cid,
                        "title": conv.title,
                        "running": rt.is_some_and(|r| r.running),
                        "pending_permission": rt.and_then(|r| r.pending_permission.as_ref()).map(|p| json!({
                            "rpc_id": p.rpc_id,
                            "title": p.title,
                            "options": p.options.iter().map(|o| json!({ "option_id": o.option_id, "name": o.name, "kind": o.kind })).collect::<Vec<_>>(),
                        })),
                        "messages": msgs,
                    }))
                } else {
                    Err(format!("Conversa {} não encontrada.", cid))
                }
            }
            "open_file" => {
                let raw_path = req
                    .params
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let line = req
                    .params
                    .get("line")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize);
                if raw_path.is_empty() {
                    Err("Parâmetro 'path' é obrigatório.".into())
                } else {
                    let candidate = PathBuf::from(raw_path);
                    let resolved = if candidate.is_absolute() {
                        candidate
                    } else {
                        self.active_cwd().join(candidate)
                    };
                    if !resolved.is_file() {
                        Err(format!("Arquivo não encontrado: '{}'", resolved.display()))
                    } else {
                        match std::fs::canonicalize(&resolved) {
                            Err(e) => Err(format!(
                                "Falha ao resolver caminho '{}': {}",
                                resolved.display(),
                                e
                            )),
                            Ok(canon_file) => {
                                if !self.is_path_inside_workspaces(&canon_file) {
                                    Err(format!(
                                        "Acesso negado: '{}' está fora dos workspaces registrados.",
                                        resolved.display()
                                    ))
                                } else {
                                    let opened_path = normalize_display_path(canon_file);
                                    self.open_file_in_editor(opened_path.clone(), line);
                                    Ok(json!({
                                        "opened": opened_path.to_string_lossy(),
                                        "line": line,
                                        "active_editor_tab": self.active_editor_tab,
                                    }))
                                }
                            }
                        }
                    }
                }
            }
            "stop_turn" => {
                task = self.update(Message::CancelTurn);
                Ok(json!({ "stopped": true, "conversation_id": self.active_conversation_id }))
            }
            "respond_permission" => {
                let Some(rpc_id) = req.params.get("rpc_id").and_then(Value::as_u64) else {
                    let _ = req.reply_tx.send(Err("Parâmetro 'rpc_id' obrigatório.".into()));
                    return Task::none();
                };
                let option_id = req
                    .params
                    .get("option_id")
                    .and_then(Value::as_str)
                    .map(String::from);
                task = self.update(Message::RespondPermission(rpc_id, option_id.clone()));
                Ok(json!({ "rpc_id": rpc_id, "option_id": option_id, "responded": true }))
            }
            "navigate" => {
                if let Some(p) = req.params.get("page").and_then(Value::as_str) {
                    self.page = match p.to_ascii_lowercase().as_str() {
                        "conversation" | "chat" => Page::Conversation,
                        "automations" => Page::Automations,
                        "customizations" => Page::Customizations,
                        "plugins" => Page::Plugins,
                        "settings" => Page::Settings,
                        other => {
                            let _ = req.reply_tx.send(Err(format!("Página desconhecida: '{}'", other)));
                            return Task::none();
                        }
                    };
                }
                if let Some(tab) = req.params.get("panel_tab").and_then(Value::as_str) {
                    self.panel_tab = match tab.to_ascii_lowercase().as_str() {
                        "summary" => PanelTab::Summary,
                        "editor" => PanelTab::Editor,
                        "review" | "diff" => PanelTab::Review,
                        "browser" => PanelTab::Browser,
                        "terminal" => PanelTab::Terminal,
                        "files" => PanelTab::Files,
                        other => {
                            let _ = req.reply_tx.send(Err(format!("Aba desconhecida: '{}'", other)));
                            return Task::none();
                        }
                    };
                    self.panel_open = true;
                }
                if let Some(open) = req.params.get("panel_open").and_then(Value::as_bool) {
                    self.panel_open = open;
                }
                Ok(json!({
                    "page": format!("{:?}", self.page),
                    "panel_open": self.panel_open,
                    "panel_tab": format!("{:?}", self.panel_tab),
                }))
            }
            other => Err(format!("Método de controle desconhecido: '{}'", other)),
        };

        let _ = req.reply_tx.send(result);
        task
    }

}
