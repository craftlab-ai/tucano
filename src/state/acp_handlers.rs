use chrono::Local;
use iced::Task;

use super::*;

fn is_local_ui_slash_command(prompt: &str) -> bool {
    let cmd = prompt
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        cmd.as_str(),
        "/review" | "/diff" | "/skills" | "/plan" | "/run" | "/exec" | "/worktree"
    )
}

impl TucanoApp {
    pub(super) fn send_acp(&self, cmd: AcpCommand) {
        if let Some(tx) = &self.acp_tx {
            let _ = tx.send(cmd);
        }
    }


    pub(super) fn ensure_session_for_conv(&self, conv_id: usize) {
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id) else {
            return;
        };
        let cwd = conv
            .worktree_path
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|p| p.id == conv.project_id)
                    .map(|p| p.path.clone())
                    .filter(|p| p.is_dir())
            })
            .unwrap_or_else(|| self.current_dir.clone());
        let worker_key = self.worker_key_for_conv(conv_id);
        let model_value = self.selected_family().map(|f| f.acp_value.clone());
        let effort = self.selected_model().and_then(|m| m.effort.clone());

        if let Some(sid) = &conv.agy_conversation_id {
            if self.loaded_sessions.contains(&(worker_key.clone(), sid.clone())) {
                return;
            }
            self.send_acp(AcpCommand::LoadSession {
                worker_key,
                conv_id: conv.id,
                session_id: sid.clone(),
                cwd,
                model_value,
                effort,
                mode: self.mode,
                mcp_servers: self.mcp_servers.clone(),
            });
            return;
        }

        self.send_acp(AcpCommand::EnsureSession {
            worker_key,
            conv_id: conv.id,
            cwd,
            model_value,
            effort,
            mode: self.mode,
            mcp_servers: self.mcp_servers.clone(),
        });
    }

    pub(super) fn ensure_session_for_active(&self) {
        self.ensure_session_for_conv(self.active_conversation_id);
    }


    pub(super) fn normalize_model_selection(&mut self) {
        if let Some(pref_name) = self.preferred_family_name.clone() {
            if let Some(idx) = self
                .agy_families
                .iter()
                .position(|f| f.name.eq_ignore_ascii_case(&pref_name))
            {
                self.agy_selected_family = idx;
            }
        }
        if let Some(pref_eff) = self.preferred_effort.clone() {
            self.agy_selected_effort = pref_eff;
        }
        if self.agy_selected_family >= self.agy_families.len() {
            self.agy_selected_family = 0;
        }
        if let Some(fam) = self.agy_families.get(self.agy_selected_family) {
            let has_effort = fam.variants.iter().any(|v| {
                v.effort
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case(&self.agy_selected_effort))
            });
            if !has_effort {
                if let Some(first_eff) = fam.variants.iter().find_map(|v| v.effort.clone()) {
                    self.agy_selected_effort = first_eff;
                }
            }
        }
    }

    pub(super) fn abort_inflight_turns_for_worker(&mut self, worker_key: &str, reason: &str) {
        let target_cids: Vec<usize> = self
            .conversations
            .iter()
            .filter(|c| self.worker_key_for_conv(c.id) == worker_key)
            .map(|c| c.id)
            .collect();

        let mut changed = false;
        for cid in target_cids {
            let mut elapsed = 0.01f32;
            if let Some(rt) = self.runtimes.get_mut(&cid) {
                elapsed = rt
                    .turn_started
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.01);
                rt.active_agent_msg_id = None;
                rt.running = false;
                rt.cancel_requested = false;
                rt.pending_permission = None;
                rt.pending_questions = None;
                rt.queued_prompt = None;
                rt.queued_prompts.clear();
            }
            self.cancel_deadlines.remove(&cid);
            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == cid) {
                for msg in &mut conv.messages {
                    if msg.streaming {
                        msg.streaming = false;
                        if let Some(w) = msg.work.as_mut() {
                            w.seconds = elapsed.max(0.01);
                        }
                        if !msg.text.is_empty() {
                            msg.text.push_str("\n\n");
                        }
                        msg.text.push_str(reason);
                        changed = true;
                    }
                }
                if changed {
                    conv.updated_at = Some(Local::now().timestamp());
                    self.dirty_conv_ids.insert(cid);
                }
            }
        }
        if changed {
            self.persist_state();
        }
    }

    pub(super) fn handle_acp_event(&mut self, ev: AcpEvent) -> Task<Message> {
        match ev {
            AcpEvent::Ready(tx) => {
                self.acp_tx = Some(tx);
                self.ensure_session_for_active();
            }
            AcpEvent::Connected {
                worker_key,
                supports_image,
                supports_embedded_context,
                mcp_capabilities,
            } => {
                self.loaded_sessions.retain(|(wk, _)| wk != &worker_key);
                if worker_key == MAIN_WORKER {
                    self.acp_supports_image = supports_image;
                    self.acp_supports_embedded_context = supports_embedded_context;
                    self.acp_mcp_capabilities = mcp_capabilities;
                    self.acp_connected = true;
                    self.acp_reconnecting = None;
                    self.agy_status_error = None;
                    self.ensure_session_for_active();
                } else if self.worker_key_for_conv(self.active_conversation_id) == worker_key {
                    self.ensure_session_for_active();
                }
            }
            AcpEvent::Reconnecting {
                worker_key,
                attempt,
            } => {
                self.loaded_sessions.retain(|(wk, _)| wk != &worker_key);
                self.abort_inflight_turns_for_worker(
                    &worker_key,
                    &format!("Conexão ACP interrompida (reconectando tentativa {}).", attempt),
                );
                if worker_key == MAIN_WORKER {
                    self.acp_connected = false;
                    self.acp_reconnecting = Some(attempt);
                }
            }
            AcpEvent::SessionReady(boot) => {
                self.agy_available = true;
                self.agy_loading_models = false;
                self.agy_status_error = None;
                let wk = self.worker_key_for_conv(boot.conv_id);
                self.loaded_sessions.insert((wk.clone(), boot.session_id.clone()));
                if !boot.models.is_empty() {
                    self.agy_families = boot.models;
                    self.normalize_model_selection();
                }
                if boot.tier_name.is_some() {
                    self.agy_tier = boot.tier_name;
                }
                if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == boot.conv_id) {
                    conv.agy_conversation_id = Some(boot.session_id.clone());
                }
                if let Some(fam) = self.selected_family().cloned() {
                    let pref_matched_fam = self
                        .preferred_family_name
                        .as_deref()
                        .is_some_and(|p| fam.name.eq_ignore_ascii_case(p));
                    if pref_matched_fam {
                        self.send_acp(AcpCommand::SetConfig {
                            worker_key: wk.clone(),
                            session_id: boot.session_id.clone(),
                            config_id: "model".into(),
                            value: fam.acp_value,
                        });
                    }
                    if self.preferred_effort.is_some() {
                        if let Some(m) = self.selected_model() {
                            if let Some(eff) = &m.effort {
                                self.send_acp(AcpCommand::SetConfig {
                                    worker_key: wk.clone(),
                                    session_id: boot.session_id.clone(),
                                    config_id: "thought_level".into(),
                                    value: eff.to_ascii_lowercase(),
                                });
                            }
                        }
                    }
                }
                self.mark_conv_dirty(boot.conv_id);
                self.persist_state();
                let queued = self
                    .runtimes
                    .get_mut(&boot.conv_id)
                    .and_then(|r| r.queued_prompt.take());
                if let Some(payload) = queued {
                    self.send_acp(AcpCommand::SendPrompt {
                        worker_key: wk,
                        session_id: boot.session_id,
                        payload,
                    });
                }
            }
            AcpEvent::SessionForked {
                new_conv_id,
                session_id,
            } => {
                let wk = self.worker_key_for_conv(new_conv_id);
                self.loaded_sessions.insert((wk, session_id.clone()));
                if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == new_conv_id) {
                    conv.agy_conversation_id = Some(session_id);
                }
                self.mark_conv_dirty(new_conv_id);
                self.persist_state();
            }
            AcpEvent::TextDelta { session_id, text } => {
                let elapsed = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .and_then(|c| self.runtimes.get(&c.id))
                    .and_then(|r| r.turn_started)
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                if let Some((_, msg)) = self.find_streaming_agent_msg_mut(&session_id) {
                    append_text_delta_dedup(&mut msg.text, &text);
                    if let Some(w) = msg.work.as_mut() {
                        w.seconds = elapsed.max(0.01);
                    }
                }
            }
            AcpEvent::ThoughtDelta { session_id, text } => {
                let elapsed = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .and_then(|c| self.runtimes.get(&c.id))
                    .and_then(|r| r.turn_started)
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                if let Some((_, msg)) = self.find_streaming_agent_msg_mut(&session_id) {
                    if let Some(w) = msg.work.as_mut() {
                        w.thought.push_str(&text);
                        w.seconds = elapsed.max(0.01);
                    }
                }
            }
            AcpEvent::ToolUpdate {
                session_id,
                tool_call_id,
                step,
                done,
            } => {
                let cid_opt = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .map(|c| c.id);
                let elapsed = cid_opt
                    .and_then(|cid| self.runtimes.get(&cid))
                    .and_then(|r| r.turn_started)
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let touched_active = cid_opt == Some(self.active_conversation_id);
                if let Some((_, msg)) = self.find_streaming_agent_msg_mut(&session_id) {
                    if let Some(w) = msg.work.as_mut() {
                        w.seconds = elapsed.max(0.01);
                        if let Some(pos) = w.tool_ids.iter().position(|id| id == &tool_call_id) {
                            if let Some(existing) = w.steps.get_mut(pos) {
                                *existing = step;
                            }
                        } else {
                            w.tool_ids.push(tool_call_id);
                            w.steps.push(step);
                        }
                    }
                }
                if done && touched_active {
                    self.rebuild_tree();
                }
            }
            AcpEvent::UsageUpdate {
                session_id,
                used,
                size,
                turn_tokens,
            } => {
                let cid_opt = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .map(|c| c.id);
                if let Some(cid) = cid_opt {
                    let rt = self.runtimes.entry(cid).or_default();
                    rt.context_used = used;
                    rt.context_size = size;
                }
                if let Some(tok) = turn_tokens {
                    if let Some((_, msg)) = self.find_streaming_agent_msg_mut(&session_id) {
                        if let Some(w) = msg.work.as_mut() {
                            w.tokens = Some(tok);
                        }
                    }
                }
            }
            AcpEvent::PermissionRequest {
                worker_key,
                request,
            } => {
                let Some(conv_id) = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&request.session_id))
                    .map(|c| c.id)
                else {
                    self.composer_notice =
                        Some("Evento órfão ignorado (sessão encerrada).".into());
                    return Task::none();
                };
                let policy = self
                    .conversations
                    .iter()
                    .find(|c| c.id == conv_id)
                    .and_then(|c| self.projects.iter().find(|p| p.id == c.project_id))
                    .map(|p| {
                        crate::workspace_config::load_workspace_config(&p.path)
                            .evaluate_command_policy(&request.title)
                    })
                    .unwrap_or(crate::workspace_config::CommandPolicy::AskUser);
                let can_auto = match policy {
                    crate::workspace_config::CommandPolicy::Block => false,
                    crate::workspace_config::CommandPolicy::AutoApprove => {
                        !request.is_question && request.warning.is_none()
                    }
                    crate::workspace_config::CommandPolicy::AskUser => {
                        !request.is_question
                            && request.warning.is_none()
                            && matches!(self.mode, Mode::Auto | Mode::AcceptEdits)
                    }
                };
                if can_auto {
                    if let Some(opt_id) = pick_auto_allow_option(&request.options).map(str::to_string)
                    {
                        self.send_acp(AcpCommand::ReplyPermission {
                            worker_key,
                            rpc_id: request.rpc_id,
                            option_id: Some(opt_id),
                        });
                        return Task::none();
                    }
                }
                let rt = self.runtimes.entry(conv_id).or_default();
                rt.pending_permission = Some(request);
            }
            AcpEvent::AskQuestions {
                session_id,
                tool_call_id,
                questions,
            } => {
                let Some(cid) = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .map(|c| c.id)
                else {
                    self.composer_notice =
                        Some("Evento órfão ignorado (sessão encerrada).".into());
                    return Task::none();
                };
                let rt = self.runtimes.entry(cid).or_default();
                let already_same = rt
                    .pending_questions
                    .as_ref()
                    .is_some_and(|pq| pq.tool_call_id == tool_call_id);
                if !already_same {
                    rt.pending_questions = Some(PendingQuestions::new(
                        tool_call_id,
                        session_id,
                        rt.active_agent_msg_id,
                        questions,
                    ));
                }
            }
            AcpEvent::TurnFinished {
                session_id,
                stop_reason,
                total_tokens,
                error,
            } => {
                let cid_opt = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&session_id))
                    .map(|c| c.id);
                let elapsed = cid_opt
                    .and_then(|cid| self.runtimes.get_mut(&cid))
                    .and_then(|r| r.turn_started.take())
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.01);
                let was_cancelled = cid_opt
                    .and_then(|cid| self.runtimes.get_mut(&cid))
                    .map(|r| std::mem::take(&mut r.cancel_requested))
                    .unwrap_or(false);
                let succeeded = error.is_none() && stop_reason != "cancelled" && !was_cancelled;
                let mut finished_msg: Option<(usize, String)> = None;
                if let Some((_, msg)) = self.find_streaming_agent_msg_mut(&session_id) {
                    msg.streaming = false;
                    if let Some(w) = msg.work.as_mut() {
                        w.seconds = elapsed.max(0.01);
                        if total_tokens.is_some() {
                            w.tokens = total_tokens;
                        }
                    }
                    if let Some(err) = error {
                        if !msg.text.is_empty() {
                            msg.text.push_str("\n\n");
                        }
                        msg.text.push_str(&format!("Erro ACP: `{}`", err));
                    } else if stop_reason == "cancelled" && msg.text.is_empty() {
                        msg.text = "Execução cancelada pelo usuário.".into();
                    } else if msg.text.trim().is_empty() {
                        msg.text = "Concluído sem texto adicional.".into();
                    }
                    finished_msg = Some((msg.id, msg.text.clone()));
                }
                let next_queued = if let Some(cid) = cid_opt {
                    self.cancel_deadlines.remove(&cid);
                    let is_bg = cid != self.active_conversation_id;
                    let next = {
                        let rt = self.runtimes.entry(cid).or_default();
                        rt.running = false;
                        rt.active_agent_msg_id = None;
                        rt.pending_permission = None;
                        if !succeeded {
                            rt.pending_questions = None;
                        } else if let Some(pq) = rt.pending_questions.as_mut() {
                            if pq.source_msg_id.is_none() {
                                pq.source_msg_id = finished_msg.as_ref().map(|(id, _)| *id);
                            }
                        } else if let Some((mid, ref txt)) = finished_msg {
                            if rt.dismissed_question_msg_id != Some(mid) {
                                if let Some(questions) = parse_fallback_questions_from_text(txt) {
                                    rt.pending_questions = Some(PendingQuestions::new(
                                        format!("fallback_{}", mid),
                                        session_id.clone(),
                                        Some(mid),
                                        questions,
                                    ));
                                }
                            }
                        }
                        if succeeded && rt.pending_questions.is_none() {
                            let mut chosen = None;
                            while let Some(p) = rt.queued_prompts.pop_front() {
                                if is_bg && is_local_ui_slash_command(&p) {
                                    let cmd = p.split_whitespace().next().unwrap_or(&p);
                                    self.composer_notice = Some(format!(
                                        "Comando local '{}' ignorado em conversa em segundo plano.",
                                        cmd
                                    ));
                                    continue;
                                }
                                chosen = Some((cid, p));
                                break;
                            }
                            chosen
                        } else {
                            None
                        }
                    };
                    if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == cid) {
                        conv.updated_at = Some(Local::now().timestamp());
                    }
                    self.mark_conv_dirty(cid);
                    next
                } else {
                    None
                };
                self.persist_state();

                let mut tasks = Vec::new();
                if cid_opt == Some(self.active_conversation_id) {
                    self.rebuild_tree();
                    tasks.push(self.trigger_review_refresh());
                }
                self.agy_loading_usage = true;
                tasks.push(fetch_usage_task());
                if let Some((cid, next_prompt)) = next_queued {
                    tasks.push(self.dispatch_prompt_for_conv(
                        cid,
                        next_prompt,
                        Vec::new(),
                        Vec::new(),
                    ));
                }
                return Task::batch(tasks);
            }
            AcpEvent::Error {
                worker_key,
                message,
            } => {
                self.loaded_sessions.retain(|(wk, _)| wk != &worker_key);
                self.abort_inflight_turns_for_worker(&worker_key, &format!("Erro ACP: `{}`", message));
                if worker_key == MAIN_WORKER {
                    self.agy_status_error = Some(message);
                    self.acp_connected = false;
                } else {
                    self.worktree_notice = Some(format!("Erro ACP ({}): {}", worker_key, message));
                }
            }
        }
        Task::none()
    }

    pub(super) fn dismiss_active_questions(&mut self) {
        let cid = self.active_conversation_id;
        let last_agent_msg_id = self
            .conversations
            .iter()
            .find(|c| c.id == cid)
            .and_then(|c| c.messages.iter().rev().find(|m| m.role == Role::Agent))
            .map(|m| m.id);
        if let Some(rt) = self.runtimes.get_mut(&cid) {
            if let Some(pq) = rt.pending_questions.take() {
                rt.dismissed_question_msg_id = pq.source_msg_id.or(last_agent_msg_id);
            }
        }
    }

    pub(super) fn restore_fallback_questions_for_conv(&mut self, conv_id: usize) {
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id) else {
            return;
        };
        let Some(last) = conv.messages.last() else {
            return;
        };
        if last.role != Role::Agent || last.streaming {
            return;
        }
        let msg_id = last.id;
        let text = last.text.clone();
        let sid = conv.agy_conversation_id.clone().unwrap_or_default();

        let should_try = self
            .runtimes
            .get(&conv_id)
            .is_none_or(|rt| {
                !rt.running
                    && rt.pending_questions.is_none()
                    && rt.dismissed_question_msg_id != Some(msg_id)
            });
        if !should_try {
            return;
        }
        if let Some(questions) = parse_fallback_questions_from_text(&text) {
            let rt = self.runtimes.entry(conv_id).or_default();
            rt.pending_questions = Some(PendingQuestions::new(
                format!("fallback_{}", msg_id),
                sid,
                Some(msg_id),
                questions,
            ));
        }
    }

    pub(super) fn find_streaming_agent_msg_mut(
        &mut self,
        session_id: &str,
    ) -> Option<(usize, &mut ChatMessage)> {
        let conv_idx = self
            .conversations
            .iter()
            .position(|c| c.agy_conversation_id.as_deref() == Some(session_id))?;
        let cid = self.conversations[conv_idx].id;
        let target_id = self.runtimes.get(&cid).and_then(|r| r.active_agent_msg_id);
        let conv = &mut self.conversations[conv_idx];
        let msg_idx = target_id
            .and_then(|mid| conv.messages.iter().position(|m| m.id == mid))
            .or_else(|| conv.messages.iter().rposition(|m| m.role == Role::Agent))?;
        conv.messages.get_mut(msg_idx).map(|m| (cid, m))
    }

}

pub(super) fn append_text_delta_dedup(dst: &mut String, delta: &str) {
    if delta.is_empty() {
        return;
    }
    if delta.len() >= 32 && (dst == delta || dst.ends_with(delta)) {
        return;
    }
    dst.push_str(delta);
}
