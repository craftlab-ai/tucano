use chrono::Local;
use iced::Task;

use super::*;

impl TucanoApp {
    pub(super) fn build_mention_prefix_items(&self, q_low: &str) -> Vec<MentionItem> {
        let mut items = Vec::new();
        if q_low.is_empty() || "diff".starts_with(q_low) {
            items.push(MentionItem {
                label: "@diff".into(),
                detail: "Alterações Git atuais (staged + working tree)".into(),
                target: MentionTarget::GitDiff,
            });
        }
        if q_low.is_empty() || "erros".starts_with(q_low) || "lsp".starts_with(q_low) {
            let (errs, warns) = self.total_lsp_diagnostics();
            items.push(MentionItem {
                label: "@erros".into(),
                detail: format!("Diagnósticos LSP ({} erros, {} avisos)", errs, warns),
                target: MentionTarget::LspErrors,
            });
        }
        items
    }

    pub(super) fn refresh_composer_popups(&mut self) -> Task<Message> {
        let val = &self.composer_input;
        if val.starts_with('/') && !val.contains(' ') {
            let q = val.to_ascii_lowercase();
            let filtered: Vec<SlashItem> = SLASH_COMMANDS
                .iter()
                .copied()
                .filter(|item| item.command.starts_with(&q))
                .collect();
            self.slash_results = filtered;
            self.slash_menu_open = !self.slash_results.is_empty();
            self.slash_selected = 0;
            self.mention_menu_open = false;
            self.mention_search_gen = self.mention_search_gen.wrapping_add(1);
            return Task::none();
        }
        self.slash_menu_open = false;

        if let Some(last_tok) = val.split_whitespace().last() {
            if !val.ends_with(' ') && last_tok.starts_with('@') {
                let q = last_tok[1..].to_string();
                let q_low = q.to_ascii_lowercase();
                let root = self.active_cwd();

                #[cfg(test)]
                {
                    let mut items = self.build_mention_prefix_items(&q_low);
                    for fm in search_files(&root, &q, 8) {
                        items.push(MentionItem {
                            label: format!("@{}", fm.rel_path),
                            detail: "Arquivo do workspace".into(),
                            target: MentionTarget::File(fm.path, fm.rel_path),
                        });
                    }
                    self.mention_results = items;
                    self.mention_menu_open = !self.mention_results.is_empty();
                    self.mention_selected = 0;
                    return Task::none();
                }

                #[cfg(not(test))]
                {
                    let items = self.build_mention_prefix_items(&q_low);
                    self.mention_results = items;
                    self.mention_menu_open = !self.mention_results.is_empty();
                    self.mention_selected = 0;
                    self.mention_search_gen = self.mention_search_gen.wrapping_add(1);
                    let gen = self.mention_search_gen;
                    let q_task = q.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || search_files(&root, &q_task, 8))
                                .await
                                .unwrap_or_default()
                        },
                        move |res| Message::MentionSearchLoaded(gen, q.clone(), res),
                    );
                }
            }
        }
        self.mention_menu_open = false;
        self.mention_search_gen = self.mention_search_gen.wrapping_add(1);
        Task::none()
    }

    pub(super) fn apply_mention_selection(&mut self, idx: usize) {
        let Some(item) = self.mention_results.get(idx).cloned() else {
            self.mention_menu_open = false;
            return;
        };
        if let Some(pos) = self.composer_input.rfind('@') {
            self.composer_input.truncate(pos);
        }
        self.composer_input.push_str(&item.label);
        self.composer_input.push(' ');
        if !self.composer_mentions.contains(&item.target) {
            self.composer_mentions.push(item.target);
        }
        self.mention_menu_open = false;
    }

    pub(super) fn apply_slash_selection(&mut self, idx: usize) -> Task<Message> {
        let Some(item) = self.slash_results.get(idx).copied() else {
            self.slash_menu_open = false;
            return Task::none();
        };
        self.slash_menu_open = false;
        if item.immediate {
            self.composer_input = item.command.to_string();
            self.handle_send_prompt()
        } else {
            let trimmed = self.composer_input.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('/') {
                self.composer_input = format!("{} {}", item.command, trimmed);
            } else {
                self.composer_input = format!("{} ", item.command);
            }
            Task::none()
        }
    }


    pub(super) fn resolve_mentions_to_resources_for_conv(
        &self,
        conv_id: usize,
        prompt: &str,
        extra_mentions: &[MentionTarget],
    ) -> Vec<PromptResource> {
        let root = self.cwd_for_conv(conv_id);
        let mut targets = extra_mentions.to_vec();

        for token in prompt.split_whitespace() {
            if let Some(rest) = token.strip_prefix('@') {
                let cleaned = rest.trim_end_matches([',', '.', ';', ':']);
                if cleaned.eq_ignore_ascii_case("diff") {
                    if !targets.contains(&MentionTarget::GitDiff) {
                        targets.push(MentionTarget::GitDiff);
                    }
                } else if cleaned.eq_ignore_ascii_case("erros") {
                    if !targets.contains(&MentionTarget::LspErrors) {
                        targets.push(MentionTarget::LspErrors);
                    }
                } else if !cleaned.is_empty() {
                    let clean_no_slash = cleaned.trim_end_matches('/');
                    let candidate = root.join(clean_no_slash.replace('/', "\\"));
                    if candidate.is_file() {
                        let t = MentionTarget::File(candidate, cleaned.to_string());
                        if !targets.contains(&t) {
                            targets.push(t);
                        }
                    } else if candidate.is_dir() && !clean_no_slash.is_empty() {
                        let t = MentionTarget::Directory(candidate, clean_no_slash.to_string());
                        if !targets.contains(&t) {
                            targets.push(t);
                        }
                    }
                }
            }
        }

        let mut resources = Vec::new();
        for t in targets {
            match t {
                MentionTarget::File(path, rel) => {
                    const MAX_RESOURCE_BYTES: usize = 64 * 1024;
                    if let Ok((bytes, _)) = read_file_bounded(&path, MAX_RESOURCE_BYTES) {
                        if !bytes.iter().take(512).any(|&b| b == 0) {
                            resources.push(PromptResource {
                                uri: path_to_file_uri(&path),
                                rel_path: rel,
                                text: String::from_utf8_lossy(&bytes).into_owned(),
                            });
                        }
                    }
                }
                MentionTarget::Directory(path, rel) => {
                    let clean_rel = rel.trim_end_matches('/');
                    let summary = build_directory_context_summary(&path, clean_rel);
                    resources.push(PromptResource {
                        uri: path_to_file_uri(&path),
                        rel_path: format!("{}/", clean_rel),
                        text: summary,
                    });
                }
                MentionTarget::GitDiff => {
                    let text = run_git_diff_bounded(&root, Duration::from_secs(5));
                    if !text.trim().is_empty() {
                        let capped = text.chars().take(64 * 1024).collect();
                        resources.push(PromptResource {
                            uri: format!("{}/.git/diff", path_to_file_uri(&root)),
                            rel_path: "git diff HEAD".into(),
                            text: capped,
                        });
                    }
                }
                MentionTarget::LspErrors => {
                    let text = self.build_lsp_errors_text();
                    resources.push(PromptResource {
                        uri: format!("{}/lsp-diagnostics", path_to_file_uri(&root)),
                        rel_path: "diagnosticos-lsp".into(),
                        text,
                    });
                }
            }
        }
        resources
    }


    pub(super) fn handle_send_prompt(&mut self) -> Task<Message> {
        let raw_prompt = self.composer_input.trim().to_string();
        if raw_prompt.is_empty() && self.composer_images.is_empty() {
            return Task::none();
        }

        if self.is_active_running() {
            if raw_prompt.is_empty() {
                self.composer_notice =
                    Some("Digite uma mensagem para enfileirar durante o turno ativo.".into());
                return Task::none();
            }
            self.composer_input.clear();
            self.context_menu_open = false;
            self.mention_menu_open = false;
            self.slash_menu_open = false;
            self.overview_open = false;
            self.model_picker_open = false;
            self.composer_notice = if self.composer_images.is_empty() {
                None
            } else {
                Some("Mensagem enfileirada (imagens anexadas permanecem no compositor).".into())
            };
            let cid = self.active_conversation_id;
            self.runtimes
                .entry(cid)
                .or_default()
                .queued_prompts
                .push_back(raw_prompt);
            return Task::none();
        }

        self.composer_input.clear();
        self.context_menu_open = false;
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.overview_open = false;
        self.model_picker_open = false;
        self.composer_notice = None;
        let images = std::mem::take(&mut self.composer_images);
        let mentions = std::mem::take(&mut self.composer_mentions);
        let cid = self.active_conversation_id;
        self.dispatch_prompt_for_conv(cid, raw_prompt, images, mentions)
    }

    pub(super) fn dispatch_prompt_for_conv(
        &mut self,
        conv_id: usize,
        raw_prompt: String,
        images: Vec<AttachedImage>,
        mentions: Vec<MentionTarget>,
    ) -> Task<Message> {
        self.dispatch_prompt_inner(conv_id, raw_prompt, images, mentions, None, true)
    }

    pub(super) fn dispatch_prompt_inner(
        &mut self,
        conv_id: usize,
        raw_prompt: String,
        images: Vec<AttachedImage>,
        mentions: Vec<MentionTarget>,
        mode_override: Option<Mode>,
        persist: bool,
    ) -> Task<Message> {
        if self.runtimes.get(&conv_id).is_some_and(|r| r.running) {
            return Task::none();
        }
        let raw_prompt = raw_prompt.trim().to_string();
        if raw_prompt.is_empty() && images.is_empty() {
            return Task::none();
        }
        let mut effective_mode = mode_override.unwrap_or(self.mode);

        if images.is_empty() {
            if raw_prompt.eq_ignore_ascii_case("/clear") {
                let wk = self.worker_key_for_conv(conv_id);
                let old_sid = self
                    .conversations
                    .iter()
                    .find(|c| c.id == conv_id)
                    .and_then(|c| c.agy_conversation_id.clone());
                if let Some(sid) = old_sid {
                    self.loaded_sessions.remove(&(wk, sid));
                }
                if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                    conv.messages.clear();
                    conv.artifacts.clear();
                    conv.active_artifact = None;
                    conv.agy_conversation_id = None;
                    conv.title = "Nova conversa".into();
                    conv.updated_at = Some(Local::now().timestamp());
                }
                if let Some(rt) = self.runtimes.get_mut(&conv_id) {
                    rt.context_used = 0;
                    rt.context_size = 0;
                    rt.cancel_requested = false;
                    rt.queued_prompt = None;
                    rt.queued_prompts.clear();
                    rt.pending_permission = None;
                    rt.pending_questions = None;
                    rt.dismissed_question_msg_id = None;
                }
                if persist {
                    self.mark_conv_dirty(conv_id);
                    self.persist_state();
                }
                self.ensure_session_for_conv(conv_id);
                return Task::none();
            }

            if raw_prompt.eq_ignore_ascii_case("/skills") {
                return self.update(Message::SetPage(Page::Customizations));
            }

            if raw_prompt.eq_ignore_ascii_case("/plan") {
                if mode_override.is_none() {
                    self.mode = Mode::Plan;
                    self.composer_notice = Some("Modo alterado para Planejar.".into());
                }
                let sid_opt = self
                    .conversations
                    .iter()
                    .find(|c| c.id == conv_id)
                    .and_then(|c| c.agy_conversation_id.clone());
                if let Some(sid) = sid_opt {
                    let worker_key = self.worker_key_for_conv(conv_id);
                    self.send_acp(AcpCommand::SetConfig {
                        worker_key,
                        session_id: sid,
                        config_id: "mode".into(),
                        value: Mode::Plan.acp_id().into(),
                    });
                }
                if persist {
                    self.persist_state();
                }
                return Task::none();
            }

            if raw_prompt
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("/plan"))
                && raw_prompt
                    .as_bytes()
                    .get(5)
                    .is_some_and(|b| b.is_ascii_whitespace())
            {
                effective_mode = Mode::Plan;
                if mode_override.is_none() {
                    self.mode = Mode::Plan;
                }
                let sid_opt = self
                    .conversations
                    .iter()
                    .find(|c| c.id == conv_id)
                    .and_then(|c| c.agy_conversation_id.clone());
                if let Some(sid) = sid_opt {
                    let worker_key = self.worker_key_for_conv(conv_id);
                    self.send_acp(AcpCommand::SetConfig {
                        worker_key,
                        session_id: sid,
                        config_id: "mode".into(),
                        value: Mode::Plan.acp_id().into(),
                    });
                }
                if persist {
                    self.persist_state();
                }
            }

            if let Some(wt_arg) = raw_prompt.strip_prefix("/worktree") {
                let name = wt_arg.trim();
                if wt_arg.is_empty() || wt_arg.starts_with(' ') {
                    let task_name = if name.is_empty() {
                        None
                    } else {
                        Some(name.to_string())
                    };
                    let proj_id = self
                        .conversations
                        .iter()
                        .find(|c| c.id == conv_id)
                        .map(|c| c.project_id)
                        .unwrap_or(self.active_project_id);
                    return self.update(Message::CreateWorktreeConversation(proj_id, task_name));
                }
            }

            if let Some(cmd) = raw_prompt
                .strip_prefix("/run ")
                .or_else(|| raw_prompt.strip_prefix("/exec "))
            {
                let cmd = cmd.trim().to_string();
                if !cmd.is_empty() {
                    self.panel_open = true;
                    self.panel_tab = PanelTab::Terminal;
                    self.term_input = cmd;
                    return self.update(Message::RunTermCommand);
                }
            }

            if raw_prompt.eq_ignore_ascii_case("/review")
                || raw_prompt.eq_ignore_ascii_case("/diff")
            {
                self.panel_open = true;
                self.panel_tab = PanelTab::Review;
                return self.trigger_review_refresh();
            }
        }

        let is_fix_errors = raw_prompt.eq_ignore_ascii_case("/fix-errors");
        let prompt = if is_fix_errors {
            let errs = self.build_lsp_errors_text();
            format!("Analise e corrija os seguintes diagnósticos LSP:\n\n{}", errs)
        } else {
            raw_prompt.clone()
        };

        let resources = self.resolve_mentions_to_resources_for_conv(conv_id, &prompt, &mentions);

        let chat_attachments: Vec<ChatAttachment> = images
            .iter()
            .map(|img| ChatAttachment {
                name: img.name.clone(),
                handle: img.handle.clone(),
            })
            .collect();
        let prompt_images: Vec<PromptImage> = images
            .into_iter()
            .map(|img| PromptImage {
                name: img.name,
                mime_type: img.mime_type,
                data_base64: base64::engine::general_purpose::STANDARD.encode(&img.bytes),
            })
            .collect();

        let display_text = if is_fix_errors {
            raw_prompt
        } else if prompt.is_empty() && !chat_attachments.is_empty() {
            "Analise as imagens anexadas.".to_string()
        } else {
            prompt.clone()
        };

        if !self.agy_available {
            let user_msg_id = self.alloc_id();
            let agent_msg_id = self.alloc_id();
            let now = Local::now();
            let mode = effective_mode;
            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                conv.messages.push(ChatMessage {
                    id: user_msg_id,
                    role: Role::User,
                    mode,
                    text: display_text,
                    attachments: chat_attachments,
                    work: None,
                    artifact_id: None,
                    created: now,
                    streaming: false,
                });
                conv.messages.push(ChatMessage {
                    id: agent_msg_id,
                    role: Role::Agent,
                    mode,
                    text: "CLI oficial `agy` não encontrada. Instale o Antigravity CLI e faça login em Configurações → Entrar com Google (`agy login`).".into(),
                    attachments: Vec::new(),
                    work: None,
                    artifact_id: None,
                    created: now,
                    streaming: false,
                });
                conv.updated_at = Some(now.timestamp());
            }
            return Task::none();
        }

        let user_msg_id = self.alloc_id();
        let agent_msg_id = self.alloc_id();
        let now = Local::now();
        let mode = effective_mode;

        let existing_sid =
            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                if conv.title == "Nova conversa" {
                    let short: String = display_text.chars().take(34).collect();
                    conv.title = if display_text.chars().count() > 34 {
                        format!("{}...", short)
                    } else {
                        short
                    };
                }
                conv.messages.push(ChatMessage {
                    id: user_msg_id,
                    role: Role::User,
                    mode,
                    text: display_text,
                    attachments: chat_attachments,
                    work: None,
                    artifact_id: None,
                    created: now,
                    streaming: false,
                });
                conv.messages.push(ChatMessage {
                    id: agent_msg_id,
                    role: Role::Agent,
                    mode,
                    text: String::new(),
                    attachments: Vec::new(),
                    work: Some(WorkLog {
                        seconds: 0.0,
                        steps: Vec::new(),
                        tool_ids: Vec::new(),
                        thought: String::new(),
                        expanded: false,
                        tokens: None,
                    }),
                    artifact_id: None,
                    created: now,
                    streaming: true,
                });
                conv.updated_at = Some(now.timestamp());
                conv.agy_conversation_id.clone()
            } else {
                None
            };

        let payload = PromptPayload {
            text: prompt,
            images: prompt_images,
            resources,
        };

        let rt = self.runtimes.entry(conv_id).or_default();
        rt.running = true;
        rt.cancel_requested = false;
        rt.turn_started = Some(Instant::now());
        rt.active_agent_msg_id = Some(agent_msg_id);
        rt.pending_permission = None;
        if let Some(pq) = rt.pending_questions.take() {
            if pq.source_msg_id.is_some() {
                rt.dismissed_question_msg_id = pq.source_msg_id;
            }
        }
        if persist {
            self.mark_conv_dirty(conv_id);
            self.persist_state();
        }

        if let Some(sid) = existing_sid {
            let worker_key = self.worker_key_for_conv(conv_id);
            self.send_acp(AcpCommand::SendPrompt {
                worker_key,
                session_id: sid,
                payload,
            });
        } else {
            if let Some(rt) = self.runtimes.get_mut(&conv_id) {
                rt.queued_prompt = Some(payload);
            }
            if effective_mode != self.mode {
                let prev_mode = std::mem::replace(&mut self.mode, effective_mode);
                self.ensure_session_for_conv(conv_id);
                self.mode = prev_mode;
            } else {
                self.ensure_session_for_conv(conv_id);
            }
        }

        Task::none()
    }

    pub(super) fn run_local_workspace_scan(&mut self, prompt: String) -> Task<Message> {
        let started = Instant::now();
        let proj = self.active_project().cloned();
        let proj_path = self.active_cwd();
        let proj_name = proj
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Workspace".into());

        let root_entries = read_entries(&proj_path);
        let steps = vec![WorkStep {
            verb: "Listou".into(),
            badge: Some("DIR".into()),
            target: proj_name.clone(),
            detail: format!("{} itens na raiz", root_entries.len()),
        }];

        let root_items: Vec<ArtifactItem> = root_entries
            .iter()
            .take(12)
            .map(|e| ArtifactItem {
                badge: badge_for(&e.path, e.is_dir),
                path: e.name.clone(),
                note: if e.is_dir {
                    "Diretório".into()
                } else {
                    human_size(e.size)
                },
            })
            .collect();

        let elapsed = started.elapsed().as_secs_f32().max(0.01);
        let user_msg_id = self.alloc_id();
        let agent_msg_id = self.alloc_id();
        let art_id = self.alloc_id();
        let has_git = proj_path.join(".git").exists();
        let has_cargo = proj_path.join("Cargo.toml").exists();

        let artifact = Artifact {
            id: art_id,
            file_name: "resumo_workspace.md".into(),
            title: format!("Inspeção: {}", proj_name),
            summary: format!(
                "Leitura real de `{}` ({} itens na raiz).",
                proj_path.display(),
                root_entries.len()
            ),
            sections: vec![ArtifactSection {
                heading: "ESTRUTURA DA RAIZ".into(),
                items: root_items,
            }],
            verification: Some(Verification {
                ok: true,
                title: "Leitura local concluída".into(),
                detail: format!(
                    "Cargo.toml: {} · Git: {}",
                    if has_cargo { "presente" } else { "ausente" },
                    if has_git { "presente" } else { "ausente" }
                ),
            }),
        };

        let now = Local::now();
        let mode = self.mode;

        if let Some(conv) = self.active_conversation_mut() {
            if conv.title == "Nova conversa" {
                let short: String = prompt.chars().take(34).collect();
                conv.title = short;
            }
            conv.messages.push(ChatMessage {
                id: user_msg_id,
                role: Role::User,
                mode,
                text: prompt,
                attachments: Vec::new(),
                work: None,
                artifact_id: None,
                created: now,
                streaming: false,
            });
            conv.artifacts.push(artifact);
            conv.active_artifact = Some(art_id);
            conv.messages.push(ChatMessage {
                id: agent_msg_id,
                role: Role::Agent,
                mode,
                text: format!(
                    "Inspecionei `{}` localmente e encontrei `{}` itens na raiz. O resumo foi aberto na aba Resumo.",
                    proj_name,
                    root_entries.len()
                ),
                attachments: Vec::new(),
                work: Some(WorkLog {
                    seconds: elapsed,
                    steps,
                    tool_ids: vec!["local-scan".into()],
                    thought: String::new(),
                    expanded: false,
                    tokens: None,
                }),
                artifact_id: Some(art_id),
                created: now,
                streaming: false,
            });
            conv.updated_at = Some(now.timestamp());
        }

        let cid = self.active_conversation_id;
        self.panel_open = true;
        self.panel_tab = PanelTab::Summary;
        self.rebuild_tree();
        self.mark_conv_dirty(cid);
        self.persist_state();
        self.trigger_review_refresh()
    }
}
