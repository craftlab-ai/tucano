use std::path::{Path, PathBuf};

use iced::widget::text_editor;

use super::*;

impl TucanoApp {
    pub fn lsp_status_for_path(&self, path: &Path) -> Option<(LspKind, LspStatus)> {
        let kind = kind_for_path(path)?;
        let root = self
            .editor_tabs
            .iter()
            .find(|t| t.path == path)
            .map(|t| t.lsp_root.clone())
            .unwrap_or_else(|| self.active_cwd());
        let status = self
            .lsp_statuses
            .get(&(kind, root))
            .cloned()
            .unwrap_or(LspStatus::Unavailable);
        Some((kind, status))
    }

    pub fn total_lsp_diagnostics(&self) -> (usize, usize) {
        let root = self.active_cwd();
        let mut errs = 0usize;
        let mut warns = 0usize;
        for (path, items) in &self.lsp_diagnostics {
            if !path_is_within(path, &root) {
                continue;
            }
            for d in items {
                match d.severity {
                    DiagSeverity::Error => errs += 1,
                    DiagSeverity::Warning => warns += 1,
                    _ => {}
                }
            }
        }
        (errs, warns)
    }


    pub(super) fn send_lsp(&self, cmd: LspCommand) {
        if let Some(tx) = &self.lsp_tx {
            let _ = tx.send(cmd);
        }
    }

    pub(super) fn active_editor_lsp_pos(&self) -> Option<(PathBuf, LspKind, PathBuf, u32, u32)> {
        if !self.lsp_enabled {
            return None;
        }
        let active_id = self.active_editor_tab?;
        let tab = self.editor_tabs.iter().find(|t| t.id == active_id)?;
        let kind = kind_for_path(&tab.path)?;
        let (line, col) = tab.content.cursor_position();
        Some((tab.lsp_root.clone(), kind, tab.path.clone(), line as u32, col as u32))
    }


    pub(super) fn open_file_in_editor(&mut self, path: PathBuf, line_no: Option<usize>) {
        if path.is_dir() {
            if !self.expanded_dirs.insert(path.clone()) {
                self.expanded_dirs.remove(&path);
            }
            self.rebuild_tree();
            return;
        }

        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("arquivo")
            .to_string();

        if let Some(existing) = self.editor_tabs.iter_mut().find(|t| t.path == path) {
            if let Some(target_line) = line_no {
                move_cursor_to_line(&mut existing.content, target_line);
            }
            let id = existing.id;
            self.active_editor_tab = Some(id);
            self.editor_notice = None;
            self.page = Page::Conversation;
            self.panel_open = true;
            self.panel_tab = PanelTab::Editor;
            self.refresh_editor_find_cache();
            return;
        }

        const MAX_EDITOR_BYTES: u64 = 2 * 1024 * 1024;
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_EDITOR_BYTES => {
                self.editor_notice = Some(format!(
                    "Arquivo muito grande para edição ({}). Limite: 2 MB.",
                    human_size(meta.len())
                ));
                return;
            }
            Err(e) => {
                self.editor_notice = Some(format!("Erro ao abrir arquivo: {}", e));
                return;
            }
            Ok(_) => {}
        }

        match std::fs::read(&path) {
            Ok(bytes) => {
                if bytes.len() as u64 > MAX_EDITOR_BYTES {
                    self.editor_notice = Some(format!(
                        "Arquivo muito grande para edição ({}). Limite: 2 MB.",
                        human_size(bytes.len() as u64)
                    ));
                    return;
                }
                if bytes.iter().take(512).any(|&b| b == 0) {
                    self.editor_notice = Some(format!(
                        "Arquivo binário não suportado: {} ({})",
                        name,
                        human_size(bytes.len() as u64)
                    ));
                    return;
                }
                let text_body = String::from_utf8_lossy(&bytes).into_owned();

                let mut content = text_editor::Content::with_text(&text_body);
                if let Some(target_line) = line_no {
                    move_cursor_to_line(&mut content, target_line);
                }

                let tab_id = self.alloc_id();
                let root = self.active_cwd();
                let lsp_kind = kind_for_path(&path);
                let lang_id = language_id_for_path(&path).to_string();
                self.editor_tabs.push(EditorTab {
                    id: tab_id,
                    path: path.clone(),
                    name,
                    content,
                    dirty: false,
                    lsp_version: 1,
                    lsp_root: root.clone(),
                });
                self.active_editor_tab = Some(tab_id);
                self.editor_notice = None;
                self.page = Page::Conversation;
                self.panel_open = true;
                self.panel_tab = PanelTab::Editor;
                self.refresh_editor_find_cache();

                if self.lsp_enabled {
                    if let Some(kind) = lsp_kind {
                        self.send_lsp(LspCommand::DidOpen {
                            root,
                            kind,
                            path,
                            language_id: lang_id,
                            version: 1,
                            text: text_body,
                        });
                    }
                }
            }
            Err(e) => {
                self.editor_notice = Some(format!("Erro ao abrir arquivo: {}", e));
            }
        }
    }


    pub(super) fn close_editor_tab_confirmed(&mut self, tab_id: usize) {
        if let Some(pos) = self.editor_tabs.iter().position(|t| t.id == tab_id) {
            let removed = self.editor_tabs.remove(pos);
            if self.lsp_enabled {
                if let Some(kind) = kind_for_path(&removed.path) {
                    self.send_lsp(LspCommand::DidClose {
                        root: removed.lsp_root,
                        kind,
                        path: removed.path,
                    });
                }
            }
            if self.active_editor_tab == Some(tab_id) {
                self.active_editor_tab = if self.editor_tabs.is_empty() {
                    None
                } else {
                    let next_idx = pos.min(self.editor_tabs.len() - 1);
                    Some(self.editor_tabs[next_idx].id)
                };
                self.refresh_editor_find_cache();
            }
            self.editor_notice = None;
        }
    }


    pub(super) fn refresh_quick_open_preview(&mut self) {
        let Some(fm) = self.quick_open_results.get(self.quick_open_index) else {
            self.quick_open_preview_path = None;
            self.quick_open_preview_content = text_editor::Content::new();
            self.quick_open_preview_note = None;
            return;
        };
        let path = fm.path.clone();
        self.quick_open_preview_path = Some(path.clone());

        const MAX_PREVIEW_BYTES: usize = 16 * 1024;
        match read_file_bounded(&path, MAX_PREVIEW_BYTES + 1) {
            Ok((bytes, total_len)) => {
                if bytes.iter().take(4096).any(|&b| b == 0) {
                    self.quick_open_preview_content = text_editor::Content::new();
                    self.quick_open_preview_note = Some(format!(
                        "Arquivo binário ({}) — sem preview textual.",
                        human_size(total_len)
                    ));
                    return;
                }
                let slice = &bytes[..bytes.len().min(MAX_PREVIEW_BYTES)];
                let raw = String::from_utf8_lossy(slice);
                let preview: String = raw.lines().take(80).collect::<Vec<_>>().join("\n");
                self.quick_open_preview_content = text_editor::Content::with_text(&preview);
                self.quick_open_preview_note =
                    if total_len > MAX_PREVIEW_BYTES as u64 || raw.lines().count() > 80 {
                        Some("Mostrando primeiras 80 linhas / 16 KB".into())
                    } else {
                        None
                    };
            }
            Err(e) => {
                self.quick_open_preview_content = text_editor::Content::new();
                self.quick_open_preview_note = Some(format!("Erro ao ler preview: {}", e));
            }
        }
    }

    pub(super) fn build_lsp_errors_text(&self) -> String {
        let root = self.active_cwd();
        let norm_root = normalize_path_key(&root);
        let mut lines = Vec::new();
        for (path, items) in &self.lsp_diagnostics {
            if !path_is_within(path, &root) {
                continue;
            }
            let rel = path
                .strip_prefix(&root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| {
                    let norm_path = normalize_path_key(path);
                    if let Some(rest) = norm_path.strip_prefix(&norm_root) {
                        rest.trim_start_matches('/').to_string()
                    } else {
                        path.to_string_lossy().replace('\\', "/")
                    }
                });
            for d in items {
                let sev = match d.severity {
                    DiagSeverity::Error => "ERRO",
                    DiagSeverity::Warning => "AVISO",
                    DiagSeverity::Info => "INFO",
                    DiagSeverity::Hint => "DICA",
                };
                lines.push(format!("[{}] {}:{}:{} — {}", sev, rel, d.line, d.col, d.message));
            }
        }
        if lines.is_empty() {
            "Nenhum diagnóstico LSP ativo no momento.".into()
        } else {
            lines.join("\n")
        }
    }

    pub fn editor_find_matches(&self) -> Vec<usize> {
        let query = self.editor_find_query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let Some(active_id) = self.active_editor_tab else {
            return Vec::new();
        };
        let Some(tab) = self.editor_tabs.iter().find(|t| t.id == active_id) else {
            return Vec::new();
        };
        let needle = query.to_lowercase();
        let text = tab.content.text();
        let mut lines = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            let hay = line.to_lowercase();
            let mut offset = 0;
            while let Some(pos) = hay[offset..].find(&needle) {
                lines.push(idx + 1);
                offset += pos + needle.len().max(1);
            }
        }
        lines
    }

    pub fn editor_find_matches_cached(&self) -> &[usize] {
        &self.editor_find_cache
    }

    pub(super) fn refresh_editor_find_cache(&mut self) {
        self.editor_find_cache = self.editor_find_matches();
    }

    pub(super) fn focus_editor_find_match(&mut self) {
        if self.editor_find_cache.is_empty() && !self.editor_find_query.trim().is_empty() {
            self.refresh_editor_find_cache();
        }
        if self.editor_find_cache.is_empty() {
            self.editor_find_index = 0;
            return;
        }
        let idx = self.editor_find_index % self.editor_find_cache.len();
        self.editor_find_index = idx;
        let line_no = self.editor_find_cache[idx];
        if let Some(active_id) = self.active_editor_tab {
            if let Some(tab) = self.editor_tabs.iter_mut().find(|t| t.id == active_id) {
                move_cursor_to_line(&mut tab.content, line_no);
            }
        }
    }

    pub fn suggest_browser_url(&self) -> Option<String> {
        if let Some(active_id) = self.active_editor_tab {
            if let Some(tab) = self.editor_tabs.iter().find(|t| t.id == active_id) {
                let is_html = tab
                    .path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
                if is_html {
                    return Some(path_to_file_uri(&tab.path));
                }
            }
        }
        let pty_key = self.active_pty_key();
        if let Some(buf) = self.pty_buffers.get(&pty_key) {
            let mut joined = String::new();
            for line in buf.visible_lines().iter().rev().take(60).rev() {
                for sp in &line.spans {
                    joined.push_str(&sp.text);
                }
                joined.push('\n');
            }
            if let Some(url) = crate::browser::extract_localhost_url(&joined) {
                return Some(url);
            }
        }
        None
    }
}
