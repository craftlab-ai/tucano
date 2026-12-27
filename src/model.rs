//! Domain types. Nothing here is pre-populated with fake content:
//! every conversation, step and artifact is created from real local actions.

use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{DateTime, Local};
use iced::widget::image::Handle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    AcceptEdits,
    Default,
    Plan,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::AcceptEdits => "Aceitar edições",
            Self::Default => "Revisar",
            Self::Plan => "Planejar",
        }
    }

    pub fn acp_id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AcceptEdits => "accept-edits",
            Self::Default => "default",
            Self::Plan => "plan",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::AcceptEdits,
            Self::AcceptEdits => Self::Default,
            Self::Default => Self::Plan,
            Self::Plan => Self::Auto,
        }
    }

    pub fn from_acp_id(s: &str) -> Self {
        match s {
            "auto" => Self::Auto,
            "accept-edits" => Self::AcceptEdits,
            "default" => Self::Default,
            "plan" => Self::Plan,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    Summary,
    Editor,
    Review,
    Browser,
    Terminal,
    Files,
}

impl PanelTab {
    pub const ALL: [PanelTab; 6] = [
        PanelTab::Summary,
        PanelTab::Editor,
        PanelTab::Review,
        PanelTab::Browser,
        PanelTab::Terminal,
        PanelTab::Files,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Summary => "Resumo",
            Self::Editor => "Editor",
            Self::Review => "Revisão",
            Self::Browser => "Navegador",
            Self::Terminal => "Terminal",
            Self::Files => "Arquivos",
        }
    }
}

pub struct EditorTab {
    pub id: usize,
    pub path: PathBuf,
    pub name: String,
    pub content: iced::widget::text_editor::Content,
    pub dirty: bool,
    pub lsp_version: i32,
    pub lsp_root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Conversation,
    Automations,
    Customizations,
    Settings,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: usize,
    pub name: String,
    pub path: PathBuf,
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkStep {
    pub verb: String,
    pub badge: Option<String>,
    pub target: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct WorkLog {
    pub seconds: f32,
    pub steps: Vec<WorkStep>,
    pub tool_ids: Vec<String>,
    pub thought: String,
    pub expanded: bool,
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Agent,
}

#[derive(Debug, Clone)]
pub struct AttachedImage {
    pub id: usize,
    pub name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub handle: Handle,
}

#[derive(Debug, Clone)]
pub struct ChatAttachment {
    pub name: String,
    pub handle: Handle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionTarget {
    File(PathBuf, String),
    GitDiff,
    LspErrors,
}

impl MentionTarget {
    pub fn chip_label(&self) -> String {
        match self {
            Self::File(_, rel) => format!("@{}", rel),
            Self::GitDiff => "@diff".into(),
            Self::LspErrors => "@erros".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionItem {
    pub label: String,
    pub detail: String,
    pub target: MentionTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashItem {
    pub command: &'static str,
    pub usage: &'static str,
    pub description: &'static str,
}

pub const SLASH_COMMANDS: [SlashItem; 7] = [
    SlashItem {
        command: "/clear",
        usage: "/clear",
        description: "Limpar histórico e iniciar nova sessão",
    },
    SlashItem {
        command: "/review",
        usage: "/review",
        description: "Abrir aba de revisão Git",
    },
    SlashItem {
        command: "/diff",
        usage: "/diff",
        description: "Atualizar e abrir diff Git",
    },
    SlashItem {
        command: "/run",
        usage: "/run <comando>",
        description: "Executar comando no terminal ConPTY",
    },
    SlashItem {
        command: "/worktree",
        usage: "/worktree <nome>",
        description: "Criar conversa paralela em Git worktree",
    },
    SlashItem {
        command: "/plan",
        usage: "/plan",
        description: "Alternar agente para modo Planejar",
    },
    SlashItem {
        command: "/fix-errors",
        usage: "/fix-errors",
        description: "Enviar diagnósticos LSP ao agente",
    },
];

#[derive(Debug, Clone, Default)]
pub struct ConvRuntime {
    pub running: bool,
    pub turn_started: Option<Instant>,
    pub active_agent_msg_id: Option<usize>,
    pub pending_permission: Option<crate::acp::PendingPermission>,
    pub queued_prompt: Option<crate::acp::PromptPayload>,
    pub context_used: u64,
    pub context_size: u64,
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub id: usize,
    pub role: Role,
    pub mode: Mode,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    pub work: Option<WorkLog>,
    pub artifact_id: Option<usize>,
    pub created: DateTime<Local>,
    pub streaming: bool,
}

#[derive(Debug, Clone)]
pub struct ArtifactItem {
    pub badge: String,
    pub path: String,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct ArtifactSection {
    pub heading: String,
    pub items: Vec<ArtifactItem>,
}

#[derive(Debug, Clone)]
pub struct Verification {
    pub ok: bool,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct Artifact {
    pub id: usize,
    pub file_name: String,
    pub title: String,
    pub summary: String,
    pub sections: Vec<ArtifactSection>,
    pub verification: Option<Verification>,
}

#[derive(Debug, Clone)]
pub struct Conversation {
    pub id: usize,
    pub project_id: usize,
    pub agy_conversation_id: Option<String>,
    pub worktree_path: Option<PathBuf>,
    pub worktree_branch: Option<String>,
    pub title: String,
    pub created: DateTime<Local>,
    pub messages: Vec<ChatMessage>,
    pub artifacts: Vec<Artifact>,
    pub active_artifact: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
    Hunk,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub number: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct DiffFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
    pub staged: bool,
    pub untracked: bool,
    pub status_code: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffComment {
    pub id: usize,
    pub file: String,
    pub line: Option<u32>,
    pub snippet: String,
    pub body: String,
}

pub fn format_diff_comments_prompt(comments: &[DiffComment]) -> String {
    let mut out = String::from("Revise e aplique os seguintes comentários feitos no diff Git:\n\n");
    for (i, c) in comments.iter().enumerate() {
        let loc = match c.line {
            Some(l) => format!("{}:{}", c.file, l),
            None => c.file.clone(),
        };
        out.push_str(&format!("{}. `{}`\n", i + 1, loc));
        if !c.snippet.trim().is_empty() {
            out.push_str(&format!("   Trecho: `{}`\n", c.snippet.trim()));
        }
        out.push_str(&format!("   Comentário: {}\n\n", c.body.trim()));
    }
    out.trim_end().to_string()
}

#[derive(Debug, Clone)]
pub enum Review {
    Loading,
    NotRepo,
    Clean,
    Changes(Vec<DiffFile>),
    Failed(String),
}

pub fn badge_for(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return "DIR".into();
    }
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.chars().take(4).collect::<String>().to_uppercase())
        .unwrap_or_else(|| "FILE".into())
}

pub fn human_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.0),
        b if b >= 1024 => format!("{} KB", b / 1024),
        b => format!("{} B", b),
    }
}

pub fn read_entries(dir: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|item| {
                    let meta = item.metadata().ok();
                    Entry {
                        name: item.file_name().to_string_lossy().into_owned(),
                        path: item.path(),
                        is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                        size: meta.as_ref().map_or(0, |m| m.len()),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Parses `git diff` output into per-file hunks.
pub fn parse_diff(raw: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut in_hunk = false;

    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("diff --git ") {
            in_hunk = false;
            let path = extract_diff_git_path(rest);
            files.push(DiffFile {
                path,
                added: 0,
                removed: 0,
                staged: false,
                untracked: false,
                status_code: "M".into(),
                lines: Vec::new(),
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };

        if line.starts_with("@@") {
            in_hunk = true;
            let mut parts = line.split_whitespace().skip(1);
            let parse = |s: Option<&str>| {
                s.and_then(|v| v.strip_prefix('-').or_else(|| v.strip_prefix('+')))
                    .and_then(|rest| rest.split(',').next())
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(1)
            };
            old_no = parse(parts.next());
            new_no = parse(parts.next());
            file.lines.push(DiffLine {
                kind: DiffKind::Hunk,
                number: None,
                text: line.to_string(),
            });
        } else if !in_hunk
            && (line.starts_with("+++") || line.starts_with("---") || line.starts_with("index "))
        {
            if let Some(p) = line.strip_prefix("+++ b/") {
                if !p.is_empty() {
                    file.path = p.to_string();
                }
            } else if let Some(p) = line.strip_prefix("--- a/") {
                if file.path.is_empty() && !p.is_empty() {
                    file.path = p.to_string();
                }
            }
            continue;
        } else if !in_hunk {
            continue;
        } else if let Some(t) = line.strip_prefix('+') {
            file.added += 1;
            file.lines.push(DiffLine {
                kind: DiffKind::Added,
                number: Some(new_no),
                text: t.to_string(),
            });
            new_no = new_no.saturating_add(1);
        } else if let Some(t) = line.strip_prefix('-') {
            file.removed += 1;
            file.lines.push(DiffLine {
                kind: DiffKind::Removed,
                number: Some(old_no),
                text: t.to_string(),
            });
            old_no = old_no.saturating_add(1);
        } else if let Some(t) = line.strip_prefix(' ') {
            file.lines.push(DiffLine {
                kind: DiffKind::Context,
                number: Some(new_no),
                text: t.to_string(),
            });
            old_no = old_no.saturating_add(1);
            new_no = new_no.saturating_add(1);
        }
    }
    files
}

fn extract_diff_git_path(rest: &str) -> String {
    if let Some(after_a) = rest.strip_prefix("a/") {
        for (idx, _) in after_a.match_indices(" b/") {
            let lhs = &after_a[..idx];
            let rhs = &after_a[idx + 3..];
            if lhs == rhs {
                return rhs.to_string();
            }
        }
    }
    rest.rfind(" b/")
        .map(|idx| rest[idx + 3..].to_string())
        .unwrap_or_else(|| rest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_diff_comments_prompt_with_locations() {
        let comments = vec![
            DiffComment {
                id: 1,
                file: "src/main.rs".into(),
                line: Some(12),
                snippet: "let x = 1;".into(),
                body: "Renomear variável".into(),
            },
            DiffComment {
                id: 2,
                file: "README.md".into(),
                line: None,
                snippet: String::new(),
                body: "Atualizar versão".into(),
            },
        ];
        let text = format_diff_comments_prompt(&comments);
        assert!(text.contains("`src/main.rs:12`"));
        assert!(text.contains("`let x = 1;`"));
        assert!(text.contains("Renomear variável"));
        assert!(text.contains("`README.md`"));
        assert!(text.contains("Atualizar versão"));
    }

    #[test]
    fn parse_diff_keeps_plus_plus_and_minus_minus_lines_inside_hunk() {
        let raw = "\
diff --git a/sample.txt b/sample.txt
index 1111111..2222222 100644
--- a/sample.txt
+++ b/sample.txt
@@ -10,4 +10,4 @@ fn demo() {
 context
---flag
+++x;
 after
";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 1);
        let f = &files[0];
        assert_eq!(f.path, "sample.txt");
        assert_eq!(f.added, 1);
        assert_eq!(f.removed, 1);
        assert_eq!(f.lines.len(), 5);
        assert_eq!(f.lines[1].kind, DiffKind::Context);
        assert_eq!(f.lines[1].number, Some(10));
        assert_eq!(f.lines[2].kind, DiffKind::Removed);
        assert_eq!(f.lines[2].text, "--flag");
        assert_eq!(f.lines[2].number, Some(11));
        assert_eq!(f.lines[3].kind, DiffKind::Added);
        assert_eq!(f.lines[3].text, "++x;");
        assert_eq!(f.lines[3].number, Some(11));
        assert_eq!(f.lines[4].kind, DiffKind::Context);
        assert_eq!(f.lines[4].number, Some(12));
    }

    #[test]
    fn parse_diff_handles_utf8_hunk_header_and_paths_with_b_slash() {
        let raw = "\
diff --git a/src/a b/c.rs b/src/a b/c.rs
index 1111111..2222222 100644
--- a/src/a b/c.rs
+++ b/src/a b/c.rs
@@ é +1 @@
+let ok = true;
";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/a b/c.rs");
        assert_eq!(files[0].added, 1);
        assert_eq!(files[0].lines.len(), 2);
        assert_eq!(files[0].lines[1].number, Some(1));
    }
}
