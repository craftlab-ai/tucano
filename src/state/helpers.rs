use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use chrono::{DateTime, Local};
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::text_editor;
use iced::Task;

use super::*;

pub(super) fn handle_panel_drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::PanelResizeMove(position.x))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left))
        | iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::PanelResizeEnd),
        _ => None,
    }
}

fn handle_shortcut_inner(
    key: Key,
    modifiers: Modifiers,
    include_popup_keys: bool,
) -> Option<Message> {
    match key {
        Key::Named(Named::Escape) => return Some(Message::PopupEscape),
        Key::Named(Named::F12) if !modifiers.control() && !modifiers.alt() => {
            return Some(Message::LspRequestDefinition);
        }
        Key::Named(Named::F2) if !modifiers.control() && !modifiers.alt() => {
            return Some(Message::LspOpenRename);
        }
        Key::Named(Named::Space) if modifiers.control() && !modifiers.alt() => {
            return Some(Message::LspRequestCompletion);
        }
        Key::Named(Named::ArrowUp)
            if include_popup_keys && !modifiers.control() && !modifiers.alt() =>
        {
            return Some(Message::PopupUp);
        }
        Key::Named(Named::ArrowDown)
            if include_popup_keys && !modifiers.control() && !modifiers.alt() =>
        {
            return Some(Message::PopupDown);
        }
        Key::Named(Named::Tab)
            if include_popup_keys && !modifiers.control() && !modifiers.alt() =>
        {
            return Some(Message::PopupAccept);
        }
        _ => {}
    }
    if modifiers.control() && !modifiers.alt() {
        if let Key::Character(c) = key {
            return match (c.to_ascii_lowercase().as_str(), modifiers.shift()) {
                ("s", false) => Some(Message::SaveActiveEditorTab),
                ("p", false) => Some(Message::ToggleQuickOpen),
                ("f", false) => Some(Message::ToggleEditorFind),
                ("f", true) => Some(Message::ToggleTextSearch),
                ("k", false) => Some(Message::LspRequestHover),
                ("n", false) => Some(Message::NewConversation),
                ("b", false) => Some(Message::ToggleSidebar),
                ("v", true) => Some(Message::PasteImageFromClipboard),
                ("a", true) => Some(Message::JumpToNextAttention),
                ("o", true) => Some(Message::ToggleFleet),
                _ => None,
            };
        }
    }
    if modifiers.alt() && modifiers.shift() && !modifiers.control() {
        if let Key::Character(c) = key {
            return match c.to_ascii_lowercase().as_str() {
                "m" => Some(Message::ToggleMode),
                "e" => Some(Message::CycleEffort),
                _ => None,
            };
        }
    }
    None
}

pub(super) fn handle_shortcut_base(key: Key, modifiers: Modifiers) -> Option<Message> {
    handle_shortcut_inner(key, modifiers, false)
}

pub(super) fn handle_shortcut(key: Key, modifiers: Modifiers) -> Option<Message> {
    handle_shortcut_inner(key, modifiers, true)
}

pub(super) fn run_git_diff_bounded(root: &Path, timeout: Duration) -> String {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["diff", "HEAD"])
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::process_host::apply_no_window_std(&mut cmd);

    let Ok(mut child) = cmd.spawn() else {
        return String::new();
    };
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return String::new();
            }
        }
    }

    reader
        .join()
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

pub(super) fn read_file_bounded(path: &Path, max_bytes: usize) -> std::io::Result<(Vec<u8>, u64)> {
    let file = std::fs::File::open(path)?;
    let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::with_capacity(max_bytes.min(total_len as usize));
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok((buf, total_len))
}

pub(super) fn build_directory_context_summary(dir: &Path, display: &str) -> String {
    const MAX_DEPTH: usize = 4;
    const MAX_ENTRIES: usize = 200;
    const IGNORED_DIRS: &[&str] = &[
        ".git",
        "target",
        "node_modules",
        ".next",
        "dist",
        ".venv",
        "__pycache__",
    ];

    fn walk_dir(
        current: &Path,
        depth: usize,
        entries_seen: &mut usize,
        truncated: &mut bool,
        lines: &mut Vec<String>,
    ) {
        if *entries_seen >= MAX_ENTRIES {
            *truncated = true;
            return;
        }
        let read_dir = match std::fs::read_dir(current) {
            Ok(rd) => rd,
            Err(err) => {
                lines.push(format!("{}(erro ao ler: {})", "  ".repeat(depth), err));
                return;
            }
        };

        let mut items: Vec<(String, PathBuf, bool, u64)> = Vec::new();
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let is_dir = meta.is_dir();
            if is_dir && IGNORED_DIRS.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
                continue;
            }
            items.push((name, path, is_dir, meta.len()));
        }

        items.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
        });

        let indent = "  ".repeat(depth);
        for (name, path, is_dir, size) in items {
            if *entries_seen >= MAX_ENTRIES {
                *truncated = true;
                return;
            }
            *entries_seen += 1;
            if is_dir {
                lines.push(format!("{}{}/", indent, name));
                if depth + 1 < MAX_DEPTH {
                    walk_dir(&path, depth + 1, entries_seen, truncated, lines);
                } else {
                    *truncated = true;
                }
            } else {
                lines.push(format!("{}{} ({})", indent, name, human_size(size)));
            }
        }
    }

    let clean_display = display.trim_end_matches('/');
    let mut lines = vec![format!("Pasta: {}/", clean_display)];
    let mut entries_seen = 0usize;
    let mut truncated = false;

    if !dir.exists() {
        lines.push("(pasta não encontrada)".into());
    } else if !dir.is_dir() {
        lines.push("(o caminho não é uma pasta)".into());
    } else {
        walk_dir(dir, 1, &mut entries_seen, &mut truncated, &mut lines);
        if entries_seen == 0 && lines.len() == 1 {
            lines.push("  (pasta vazia)".into());
        } else if truncated {
            lines.push(format!(
                "  ... (truncado no limite de {} entradas ou profundidade {})",
                MAX_ENTRIES, MAX_DEPTH
            ));
        }
    }

    lines.join("\n")
}

pub(super) async fn load_git_history(cwd: PathBuf) -> Vec<GitCommitSummary> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(["log", "-n", "15", "--pretty=format:%h|%s|%ar"])
        .current_dir(&cwd);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(out) = cmd.output().await else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '|');
            let hash = parts.next()?.trim().to_string();
            let subject = parts.next()?.trim().to_string();
            let relative_date = parts.next().unwrap_or("").trim().to_string();
            if hash.is_empty() {
                None
            } else {
                Some(GitCommitSummary {
                    hash,
                    subject,
                    relative_date,
                })
            }
        })
        .collect()
}

pub(super) async fn load_git_commit_diff(cwd: PathBuf, hash: String) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(["show", "--stat", "--patch", "--no-color", &hash])
        .current_dir(&cwd);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Falha ao executar git show: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn load_or_backup_state(state_path: &Path) -> Option<PersistedState> {
    match load_state_with_jsonl(state_path) {
        Ok(saved) => Some(saved),
        Err(_) => {
            let mut bak_os = state_path.as_os_str().to_os_string();
            bak_os.push(".bak");
            let bak_path = PathBuf::from(bak_os);

            let mut corrupt_os = state_path.as_os_str().to_os_string();
            corrupt_os.push(".corrupt");
            let corrupt_path = PathBuf::from(corrupt_os);

            if state_path.exists() {
                let _ = std::fs::copy(state_path, &corrupt_path);
            }

            if bak_path.exists() {
                load_state_with_jsonl(&bak_path).ok()
            } else {
                None
            }
        }
    }
}

pub(super) fn parse_file_uri(uri: &str) -> Option<PathBuf> {
    if let Some(rest) = uri.strip_prefix("file://localhost/") {
        return file_uri_to_path(&format!("file:///{}", rest));
    }
    if uri.starts_with("file:///") {
        return file_uri_to_path(uri);
    }
    if let Some(unc_rest) = uri.strip_prefix("file://") {
        let path = file_uri_to_path(&format!("file:///{}", unc_rest))?;
        let s = path.to_string_lossy();
        #[cfg(target_os = "windows")]
        {
            return Some(PathBuf::from(format!("\\\\{}", s.trim_start_matches('\\'))));
        }
        #[cfg(not(target_os = "windows"))]
        {
            return Some(PathBuf::from(format!("//{}", s.trim_start_matches('/'))));
        }
    }
    None
}

pub fn default_user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

pub type PageAssets = (
    Vec<(String, PathBuf)>,
    Vec<CustomizationItem>,
    Vec<(LspKind, bool)>,
);

pub fn scan_page_assets(root: &Path) -> PageAssets {
    let home = default_user_home();
    scan_page_assets_with_home(root, home.as_deref())
}

pub fn scan_page_assets_with_home(root: &Path, user_home: Option<&Path>) -> PageAssets {
    let workflows = scan_candidate_files(
        root,
        &[".agent/workflows", ".gemini/workflows", ".github/workflows"],
    );
    let docs = scan_customizations(root, user_home);
    let lsp_detected = LspKind::ALL
        .iter()
        .map(|&k| (k, find_lsp_binary(k).is_some()))
        .collect();
    (workflows, docs, lsp_detected)
}

pub fn filter_customizations<'a>(
    items: &'a [CustomizationItem],
    filter: CustomizationFilter,
    query: &str,
) -> Vec<&'a CustomizationItem> {
    let q = query.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|item| match filter {
            CustomizationFilter::All => true,
            CustomizationFilter::Project => item.scope == CustomizationScope::Project,
            CustomizationFilter::Global => item.scope == CustomizationScope::Global,
        })
        .filter(|item| {
            if q.is_empty() {
                return true;
            }
            item.name.to_ascii_lowercase().contains(&q)
                || item.label.to_ascii_lowercase().contains(&q)
                || item
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

pub fn scan_customizations(
    project_root: &Path,
    user_home: Option<&Path>,
) -> Vec<CustomizationItem> {
    let mut items = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    // 1. Regras e instruções do projeto ativo
    for rel in ["AGENTS.md", "GEMINI.md", "CLAUDE.md", ".cursorrules"] {
        let path = project_root.join(rel);
        push_unique_customization(
            &mut items,
            &mut seen,
            CustomizationItem {
                name: rel.to_string(),
                label: rel.to_string(),
                description: None,
                scope: CustomizationScope::Project,
                kind: CustomizationKind::Rule,
                path,
            },
        );
    }

    // Regras em .gemini/rules no projeto ativo
    scan_rules_dir(
        &project_root.join(".gemini/rules"),
        ".gemini/rules",
        CustomizationScope::Project,
        &mut items,
        &mut seen,
    );

    // Skills do projeto ativo (.agents/skills e .gemini/skills)
    for rel in [".agents/skills", ".gemini/skills"] {
        scan_skills_dir(
            &project_root.join(rel),
            rel,
            CustomizationScope::Project,
            &mut items,
            &mut seen,
        );
    }

    // 2. Regras e skills globais nos diretórios padrão do usuário
    if let Some(home) = user_home {
        for (rel_sub, display_label, name) in [
            (".gemini/GEMINI.md", "~/.gemini/GEMINI.md", "GEMINI.md"),
            (".gemini/AGENTS.md", "~/.gemini/AGENTS.md", "AGENTS.md"),
        ] {
            let path = home.join(rel_sub);
            push_unique_customization(
                &mut items,
                &mut seen,
                CustomizationItem {
                    name: name.to_string(),
                    label: display_label.to_string(),
                    description: None,
                    scope: CustomizationScope::Global,
                    kind: CustomizationKind::Rule,
                    path,
                },
            );
        }

        let mut global_skills = Vec::new();
        scan_skills_dir(
            &home.join(".gemini/config/skills"),
            "~/.gemini/config/skills",
            CustomizationScope::Global,
            &mut global_skills,
            &mut seen,
        );
        scan_skills_dir(
            &home.join(".agents/skills"),
            "~/.agents/skills",
            CustomizationScope::Global,
            &mut global_skills,
            &mut seen,
        );

        let plugins_dir = home.join(".gemini/config/plugins");
        if plugins_dir.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&plugins_dir) {
                let mut plugin_entries: Vec<_> = rd.flatten().collect();
                plugin_entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
                for plugin_entry in plugin_entries.into_iter().take(100) {
                    let plugin_path = plugin_entry.path();
                    if !plugin_path.is_dir() {
                        continue;
                    }
                    let plugin_name = plugin_entry.file_name().to_string_lossy().into_owned();
                    let skills_dir = plugin_path.join("skills");
                    let prefix = format!("~/.gemini/config/plugins/{}/skills", plugin_name);
                    scan_skills_dir(
                        &skills_dir,
                        &prefix,
                        CustomizationScope::Global,
                        &mut global_skills,
                        &mut seen,
                    );
                }
            }
        }

        global_skills.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.label.cmp(&b.label))
        });
        items.extend(global_skills);
    }

    items
}

pub(super) fn canonical_dedup_key(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(resolved.to_string_lossy().to_lowercase())
    }
    #[cfg(not(target_os = "windows"))]
    {
        resolved
    }
}

pub(super) fn push_unique_customization(
    items: &mut Vec<CustomizationItem>,
    seen: &mut HashSet<PathBuf>,
    item: CustomizationItem,
) {
    if !item.path.is_file() {
        return;
    }
    if seen.insert(canonical_dedup_key(&item.path)) {
        items.push(item);
    }
}

pub(super) fn scan_rules_dir(
    dir: &Path,
    display_prefix: &str,
    scope: CustomizationScope,
    items: &mut Vec<CustomizationItem>,
    seen: &mut HashSet<PathBuf>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for entry in entries.into_iter().take(100) {
        let ep = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if ep.is_file() {
            push_unique_customization(
                items,
                seen,
                CustomizationItem {
                    name: name.clone(),
                    label: format!("{}/{}", display_prefix, name),
                    description: None,
                    scope,
                    kind: CustomizationKind::Rule,
                    path: ep,
                },
            );
        } else if ep.is_dir() {
            let skill_md = ep.join("SKILL.md");
            if skill_md.is_file() {
                let (fm_name, fm_desc) = read_skill_frontmatter(&skill_md);
                push_unique_customization(
                    items,
                    seen,
                    CustomizationItem {
                        name: fm_name.unwrap_or_else(|| name.clone()),
                        label: format!("{}/{}/SKILL.md", display_prefix, name),
                        description: fm_desc,
                        scope,
                        kind: CustomizationKind::Skill,
                        path: skill_md,
                    },
                );
            }
        }
    }
}

pub(super) fn scan_skills_dir(
    dir: &Path,
    display_prefix: &str,
    scope: CustomizationScope,
    items: &mut Vec<CustomizationItem>,
    seen: &mut HashSet<PathBuf>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for entry in entries.into_iter().take(300) {
        let ep = entry.path();
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        if ep.is_dir() {
            let skill_md = ep.join("SKILL.md");
            if skill_md.is_file() {
                let (fm_name, fm_desc) = read_skill_frontmatter(&skill_md);
                push_unique_customization(
                    items,
                    seen,
                    CustomizationItem {
                        name: fm_name.unwrap_or_else(|| entry_name.clone()),
                        label: format!("{}/{}/SKILL.md", display_prefix, entry_name),
                        description: fm_desc,
                        scope,
                        kind: CustomizationKind::Skill,
                        path: skill_md,
                    },
                );
            }
        } else if ep.is_file() && scope == CustomizationScope::Project {
            push_unique_customization(
                items,
                seen,
                CustomizationItem {
                    name: entry_name.clone(),
                    label: format!("{}/{}", display_prefix, entry_name),
                    description: None,
                    scope,
                    kind: CustomizationKind::Skill,
                    path: ep,
                },
            );
        }
    }
}

pub(super) fn read_skill_frontmatter(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(file) = std::fs::File::open(path) else {
        return (None, None);
    };
    let mut buf = Vec::new();
    if file.take(4096).read_to_end(&mut buf).is_err() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&buf);
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }

    let mut name: Option<String> = None;
    let mut desc: Option<String> = None;
    let mut expect_block_desc = false;

    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            break;
        }
        if expect_block_desc {
            if line.starts_with(' ') || line.starts_with('\t') {
                if !trimmed.is_empty() {
                    desc = Some(truncate_chars(trimmed, 140));
                    expect_block_desc = false;
                }
                continue;
            } else {
                expect_block_desc = false;
            }
        }
        if let Some(val) = trimmed.strip_prefix("name:") {
            let clean = val.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !clean.is_empty() {
                name = Some(clean.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("description:") {
            let clean = val.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if clean == "|" || clean == ">" || clean == "|-" || clean == ">-" {
                expect_block_desc = true;
            } else if !clean.is_empty() {
                desc = Some(truncate_chars(clean, 140));
            }
        }
    }

    (name, desc)
}

pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", prefix.trim_end())
    } else {
        prefix
    }
}

pub(super) fn scan_candidate_files(root: &Path, rels: &[&str]) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for rel in rels {
        let p = root.join(rel);
        if p.is_file() {
            found.push(((*rel).to_string(), p));
        } else if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                let mut entries: Vec<_> = rd.flatten().collect();
                entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
                for entry in entries.into_iter().take(20) {
                    let ep = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if ep.is_file() {
                        found.push((format!("{}/{}", rel, name), ep));
                    } else if ep.is_dir() {
                        let skill_md = ep.join("SKILL.md");
                        if skill_md.is_file() {
                            found.push((format!("{}/{}/SKILL.md", rel, name), skill_md));
                        }
                    }
                }
            }
        }
    }
    found
}

pub(super) fn extract_lines_around(path: &Path, line_1based: usize, radius: usize) -> String {
    const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
    let Ok(file) = std::fs::File::open(path) else {
        return String::new();
    };
    if file.metadata().is_ok_and(|m| m.len() > MAX_READ_BYTES) && line_1based > 10_000 {
        return String::new();
    }
    let idx = line_1based.saturating_sub(1);
    let start = idx.saturating_sub(radius);
    let end = idx.saturating_add(radius).saturating_add(1);
    let reader = BufReader::new(file.take(MAX_READ_BYTES));
    let mut lines = Vec::new();
    for (i, line_res) in reader.lines().enumerate() {
        if i >= end {
            break;
        }
        let Ok(line) = line_res else {
            break;
        };
        if i >= start {
            lines.push(format!("{:>4} | {}", i + 1, line));
        }
    }
    lines.join("\n")
}

pub(super) fn parse_rfc3339_local(s: &str) -> DateTime<Local> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Local))
        .unwrap_or_else(|_| Local::now())
}

pub(super) fn move_cursor_to_line(content: &mut text_editor::Content, line_no_1based: usize) {
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentStart));
    for _ in 0..line_no_1based.saturating_sub(1) {
        content.perform(text_editor::Action::Move(text_editor::Motion::Down));
    }
}

pub(super) fn open_in_browser(url: &str) {
    let allowed = url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("file://");
    if !allowed {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

pub(super) fn fetch_models_task() -> Task<Message> {
    Task::perform(fetch_models(), Message::ModelsLoaded)
}

pub(super) fn fetch_usage_task() -> Task<Message> {
    Task::perform(fetch_usage(), Message::UsageLoaded)
}

pub(super) fn run_git_action_task(
    conv_id: usize,
    dir: PathBuf,
    args: Vec<String>,
    ok_msg: String,
) -> Task<Message> {
    Task::perform(
        async move {
            let mut cmd = tokio::process::Command::new("git");
            cmd.args(&args)
                .current_dir(&dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(target_os = "windows")]
            cmd.creation_flags(CREATE_NO_WINDOW);
            match cmd.output().await {
                Ok(out) if out.status.success() => Ok(ok_msg),
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let detail = if !err.is_empty() { err } else { stdout };
                    Err(format!("Erro git: {}", detail))
                }
                Err(e) => Err(format!("Falha ao executar git: {}", e)),
            }
        },
        move |res| Message::GitActionFinished(conv_id, res),
    )
}

pub(super) async fn create_github_pr(dir: PathBuf) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new("gh");
    cmd.args(["pr", "create", "--fill"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    match cmd.output().await {
        Ok(out) if out.status.success() => {
            let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(if url.is_empty() {
                "Pull Request criado.".into()
            } else {
                url
            })
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Err(if !err.is_empty() { err } else { stdout })
        }
        Err(e) => Err(format!(
            "CLI oficial 'gh' não disponível no PATH ({}). Instale GitHub CLI para criar PRs.",
            e
        )),
    }
}

pub(super) fn load_git_review_task(conv_id: usize, dir: PathBuf) -> Task<Message> {
    Task::perform(
        async move {
            let run_git = |args: &[&str]| {
                let mut cmd = tokio::process::Command::new("git");
                cmd.args(args)
                    .current_dir(&dir)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                #[cfg(target_os = "windows")]
                cmd.creation_flags(CREATE_NO_WINDOW);
                cmd.output()
            };

            match run_git(&["rev-parse", "--is-inside-work-tree"]).await {
                Err(e) => return Review::Failed(format!("git indisponível: {}", e)),
                Ok(out) if !out.status.success() => return Review::NotRepo,
                Ok(_) => {}
            }

            let mut files: Vec<DiffFile> = Vec::new();

            // 1. Staged changes
            if let Ok(out) = run_git(&["diff", "--cached"]).await {
                let raw = String::from_utf8_lossy(&out.stdout);
                for mut f in parse_diff(&raw) {
                    f.staged = true;
                    f.status_code = "STAGED".into();
                    files.push(f);
                }
            }

            // 2. Unstaged changes
            if let Ok(out) = run_git(&["diff"]).await {
                let raw = String::from_utf8_lossy(&out.stdout);
                for mut f in parse_diff(&raw) {
                    f.staged = false;
                    f.status_code = "MOD".into();
                    files.push(f);
                }
            }

            // 3. Untracked files from git status --porcelain
            if let Ok(out) = run_git(&["-c", "core.quotepath=false", "status", "--porcelain"]).await {
                let status_raw = String::from_utf8_lossy(&out.stdout);
                for line in status_raw.lines() {
                    if let Some(rel) = line.strip_prefix("?? ") {
                        let rel = rel.trim().trim_matches('"').to_string();
                        let full = dir.join(&rel);
                        let mut dlines = Vec::new();
                        let mut added = 0u32;
                        if full.is_file() {
                            if let Ok((bytes, _)) = read_file_bounded(&full, 32 * 1024) {
                                if !bytes.iter().take(512).any(|&b| b == 0) {
                                    let txt = String::from_utf8_lossy(&bytes);
                                    for (idx, l) in txt.lines().take(120).enumerate() {
                                        added += 1;
                                        dlines.push(DiffLine {
                                            kind: DiffKind::Added,
                                            number: Some((idx + 1) as u32),
                                            text: l.to_string(),
                                        });
                                    }
                                }
                            }
                        }
                        files.push(DiffFile {
                            path: rel,
                            added,
                            removed: 0,
                            staged: false,
                            untracked: true,
                            status_code: "NEW".into(),
                            lines: dlines,
                        });
                    }
                }
            }

            if files.is_empty() {
                Review::Clean
            } else {
                Review::Changes(files)
            }
        },
        move |rev| Message::ReviewLoaded(conv_id, rev),
    )
}
